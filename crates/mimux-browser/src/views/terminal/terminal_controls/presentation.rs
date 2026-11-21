use leptos_i18n::td_string;
use mimux_i18n::Locale;
use mimux_models::{
    TerminalActionAppearance, TerminalActionCatalog,
    rgb_color::RgbColor,
    terminal_controls::{TerminalControlTarget, TerminalControlWidget},
};

use crate::views::terminal::terminal_actions::{
    terminal_action_icon, terminal_action_presentation,
};

#[derive(Clone, PartialEq)]
pub(crate) struct ControlPresentation {
    pub label: String,
    pub detail: String,
    pub icon: icondata::Icon,
    pub color: Option<RgbColor>,
}
pub(crate) fn presentation(
    target: TerminalControlTarget,
    locale: Locale,
    actions: &TerminalActionCatalog,
) -> ControlPresentation {
    let widget = match target {
        TerminalControlTarget::Action(id) => {
            if let Some(action) = actions.find_unsupported(id) {
                let appearance = action.appearance();
                return ControlPresentation {
                    label: appearance
                        .and_then(TerminalActionAppearance::label)
                        .map_or_else(
                            || td_string!(locale, floating_controls.unsupported_action).to_owned(),
                            ToString::to_string,
                        ),
                    detail: td_string!(locale, floating_controls.unsupported_action_hint)
                        .to_owned(),
                    icon: appearance.map_or(icondata::LuTriangleAlert, |appearance| {
                        terminal_action_icon(appearance.icon().as_ref())
                    }),
                    color: appearance.and_then(TerminalActionAppearance::color),
                };
            }
            if let Some(action) = actions.find_supported(id) {
                let action = terminal_action_presentation(locale, action);
                return ControlPresentation {
                    label: action.label,
                    detail: action.detail,
                    icon: action.icon,
                    color: action.color,
                };
            }
            return ControlPresentation {
                label: td_string!(locale, terminal_layouts.not_found).to_owned(),
                detail: String::new(),
                icon: icondata::LuTriangleAlert,
                color: None,
            };
        }
        TerminalControlTarget::Widget(widget) => widget,
    };
    let (label, detail, icon) = match widget {
        TerminalControlWidget::KeyboardJoystick => (
            td_string!(locale, floating_controls.keyboard_joystick),
            td_string!(locale, floating_controls.keyboard_joystick_hint),
            icondata::LuKeyboard,
        ),
        TerminalControlWidget::SessionNavigation => (
            td_string!(locale, floating_controls.session_navigation),
            td_string!(locale, floating_controls.session_navigation_hint),
            icondata::LuPanelTop,
        ),
        TerminalControlWidget::KeyboardDpad => (
            td_string!(locale, floating_controls.keyboard_dpad),
            td_string!(locale, floating_controls.keyboard_dpad_hint),
            icondata::LuMove,
        ),
        TerminalControlWidget::ArrowKeys => {
            return ControlPresentation {
                label: td_string!(locale, floating_controls.arrow_keys).to_owned(),
                detail: String::new(),
                icon: icondata::LuArrowLeftRight,
                color: None,
            };
        }
        TerminalControlWidget::ScrollRoller => (
            td_string!(locale, floating_controls.scroll_roller),
            td_string!(locale, floating_controls.scroll_roller_hint),
            icondata::LuChevronsUpDown,
        ),
        TerminalControlWidget::CommandMenu => (
            td_string!(locale, floating_controls.command_menu),
            td_string!(locale, floating_controls.command_menu_hint),
            icondata::LuCommand,
        ),
        TerminalControlWidget::QuickRead => (
            td_string!(locale, floating_controls.quick_read),
            td_string!(locale, floating_controls.quick_read_hint),
            icondata::LuFiles,
        ),
    };
    ControlPresentation {
        label: label.to_owned(),
        detail: detail.to_owned(),
        icon,
        color: None,
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        TerminalActionAppearance, TerminalActionCatalog, TerminalActionIcon, TerminalActionId,
        TerminalActionLabel, UnsupportedTerminalAction,
    };

    use super::*;

    fn action_target(id: i64) -> TerminalControlTarget {
        TerminalControlTarget::Action(TerminalActionId::try_new(id).unwrap())
    }

    #[test]
    fn unsupported_action_control_keeps_its_label_and_says_it_needs_a_newer_app() {
        let actions = TerminalActionCatalog::new(
            Vec::new(),
            vec![UnsupportedTerminalAction::new(
                TerminalActionId::try_new(2).unwrap(),
                Some(TerminalActionAppearance::new(
                    Some(TerminalActionLabel::try_new("pwf".to_owned()).unwrap()),
                    TerminalActionIcon::try_new("list-todo".to_owned()).unwrap(),
                    None,
                )),
            )],
        );

        let control = presentation(action_target(2), Locale::en, &actions);

        assert_eq!(control.label, "pwf");
        assert_eq!(
            control.detail,
            td_string!(Locale::en, floating_controls.unsupported_action_hint)
        );
    }

    #[test]
    fn unsupported_action_control_without_an_appearance_reads_as_unavailable() {
        let actions = TerminalActionCatalog::new(
            Vec::new(),
            vec![UnsupportedTerminalAction::new(
                TerminalActionId::try_new(2).unwrap(),
                None,
            )],
        );

        let control = presentation(action_target(2), Locale::en, &actions);

        assert_eq!(
            control.label,
            td_string!(Locale::en, floating_controls.unsupported_action)
        );
        assert_eq!(control.icon, icondata::LuTriangleAlert);
    }
}
