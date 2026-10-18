use leptos_i18n::td_string;
use mimux_i18n::Locale;
use mimux_models::{
    TerminalAction,
    rgb_color::RgbColor,
    terminal_controls::{TerminalControlTarget, TerminalControlWidget},
};

use crate::views::terminal::terminal_actions::terminal_action_presentation;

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
    actions: &[TerminalAction],
) -> ControlPresentation {
    let widget = match target {
        TerminalControlTarget::Action(id) => {
            if let Some(action) = actions.iter().find(|action| action.id() == id) {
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
