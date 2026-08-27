//! Active-profile command-palette state and actions.

mod get_cmd_palette_actions;

use leptos::prelude::*;
use leptos_i18n::td_string;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    CmdPaletteAction, CmdPaletteActionId, CmdPaletteBuiltInAction, CmdPaletteMenu,
    CmdPaletteMenuId, CmdPaletteMenuTarget, ProfileCmdPalette,
};
use thiserror::Error;

use self::get_cmd_palette_actions::{GetCmdPaletteActionsError, get_cmd_palette_actions};
use super::project_icon_catalog::PROJECT_ICON_OPTIONS;
use crate::shared::{
    grpc::log_request_error,
    ui::radial_menu::{
        RadialMenuAction, RadialMenuGraph, RadialMenuGraphError, RadialMenuItem, RadialMenuItems,
        RadialMenuItemsError, RadialMenuWheel,
        use_radial_menu::{RadialMenuState, use_radial_menu},
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum CmdPaletteActionSelection {
    Custom(CmdPaletteAction),
    BuiltIn(CmdPaletteBuiltInAction),
}

#[derive(Clone, Copy)]
pub(crate) struct CmdPaletteActionHandlers {
    is_available: Callback<CmdPaletteActionSelection, bool>,
    on_activate: Callback<CmdPaletteActionSelection, bool>,
}

impl CmdPaletteActionHandlers {
    #[must_use]
    pub(crate) fn new(
        is_available: Callback<CmdPaletteActionSelection, bool>,
        on_activate: Callback<CmdPaletteActionSelection, bool>,
    ) -> Self {
        Self {
            is_available,
            on_activate,
        }
    }

    fn bind(self, selection: CmdPaletteActionSelection) -> RadialMenuAction {
        let available_selection = selection.clone();
        let is_available = self.is_available;
        let on_activate = self.on_activate;
        RadialMenuAction::new(
            move || is_available.run(available_selection.clone()),
            move || on_activate.run(selection.clone()),
        )
    }
}

pub(crate) fn use_cmd_palette_actions_menu(
    action_handlers: CmdPaletteActionHandlers,
) -> RadialMenuState {
    let i18n = use_i18n();
    let resource = get_cmd_palette_actions();
    let graph_result = Memo::new_with_compare(
        move |_| {
            let locale = i18n.get_locale();
            match resource.get() {
                None | Some(Ok(None)) => Ok(None),
                Some(Ok(Some(cmd_palette))) => {
                    build_radial_menu_graph(&cmd_palette, locale, action_handlers).map(Some)
                }
                Some(Err(error)) => Err(CmdPaletteActionsMenuError::Load(error)),
            }
        },
        |_, _| true,
    );
    Effect::new(move |_| {
        if let Err(error) = graph_result.get() {
            log_request_error("loading command palette radial menu", &error);
        }
    });
    let graph = Signal::derive(move || graph_result.get().ok().flatten());

    use_radial_menu(graph)
}

fn build_radial_menu_graph(
    cmd_palette: &ProfileCmdPalette,
    locale: Locale,
    action_handlers: CmdPaletteActionHandlers,
) -> Result<RadialMenuGraph, CmdPaletteActionsMenuError> {
    let wheels = cmd_palette
        .graph()
        .menus()
        .iter()
        .map(|menu| build_radial_menu_wheel(cmd_palette, menu, locale, action_handlers))
        .collect::<Result<_, _>>()?;
    Ok(RadialMenuGraph::try_new(
        cmd_palette_menu_key(cmd_palette.graph().root_menu_id()),
        wheels,
    )?)
}

fn build_radial_menu_wheel(
    cmd_palette: &ProfileCmdPalette,
    menu: &CmdPaletteMenu,
    locale: Locale,
    action_handlers: CmdPaletteActionHandlers,
) -> Result<RadialMenuWheel, CmdPaletteActionsMenuError> {
    let items = menu
        .entries()
        .iter()
        .map(|target| build_radial_menu_item(cmd_palette, target, locale, action_handlers))
        .collect::<Result<_, _>>()?;
    let items = RadialMenuItems::try_new(items)?;
    Ok(RadialMenuWheel::new(
        cmd_palette_menu_key(menu.id()),
        menu.label().as_ref(),
        cmd_palette_icon(menu.icon().as_ref()),
        items,
    ))
}

fn build_radial_menu_item(
    cmd_palette: &ProfileCmdPalette,
    target: &CmdPaletteMenuTarget,
    locale: Locale,
    action_handlers: CmdPaletteActionHandlers,
) -> Result<RadialMenuItem, CmdPaletteActionsMenuError> {
    match target {
        CmdPaletteMenuTarget::CmdPaletteAction(cmd_palette_action_id) => {
            let action = cmd_palette.action(*cmd_palette_action_id).ok_or(
                CmdPaletteActionsMenuError::ActionNotFound {
                    cmd_palette_action_id: *cmd_palette_action_id,
                },
            )?;
            let selection = CmdPaletteActionSelection::Custom(action.clone());
            Ok(RadialMenuItem::action(
                cmd_palette_action_key(*cmd_palette_action_id),
                action.label().as_ref(),
                cmd_palette_icon(action.icon().as_ref()),
                action_handlers.bind(selection),
            ))
        }
        CmdPaletteMenuTarget::BuiltIn(action) => {
            let (label, icon) = built_in_presentation(locale, *action);
            let selection = CmdPaletteActionSelection::BuiltIn(*action);
            Ok(RadialMenuItem::action(
                cmd_palette_built_in_action_key(*action),
                label,
                icon,
                action_handlers.bind(selection),
            ))
        }
        CmdPaletteMenuTarget::Menu(cmd_palette_menu_id) => {
            let menu = cmd_palette
                .graph()
                .menus()
                .iter()
                .find(|menu| menu.id() == *cmd_palette_menu_id)
                .ok_or(CmdPaletteActionsMenuError::MenuNotFound {
                    cmd_palette_menu_id: *cmd_palette_menu_id,
                })?;
            let key = cmd_palette_menu_key(*cmd_palette_menu_id);
            Ok(RadialMenuItem::menu(
                key.clone(),
                menu.label().as_ref(),
                cmd_palette_icon(menu.icon().as_ref()),
                key,
            ))
        }
    }
}

fn cmd_palette_menu_key(cmd_palette_menu_id: CmdPaletteMenuId) -> String {
    format!("menu:{cmd_palette_menu_id}")
}

fn cmd_palette_action_key(cmd_palette_action_id: CmdPaletteActionId) -> String {
    format!("action:{cmd_palette_action_id}")
}

fn cmd_palette_built_in_action_key(action: CmdPaletteBuiltInAction) -> String {
    format!("built-in:{action}")
}

fn built_in_presentation(
    locale: Locale,
    action: CmdPaletteBuiltInAction,
) -> (String, icondata::Icon) {
    match action {
        CmdPaletteBuiltInAction::OpenTerminalPicker => (
            td_string!(locale, terminal_palette.open_terminal_picker).to_owned(),
            icondata::LuSquareTerminal,
        ),
        CmdPaletteBuiltInAction::PasteClipboard => (
            td_string!(locale, terminal_palette.paste_clipboard).to_owned(),
            icondata::LuClipboardPaste,
        ),
        CmdPaletteBuiltInAction::BeginSelection => (
            td_string!(locale, terminal_palette.select_text).to_owned(),
            icondata::LuTextSelect,
        ),
        CmdPaletteBuiltInAction::OpenSettings => (
            td_string!(locale, common.settings).to_owned(),
            icondata::LuSettings2,
        ),
        CmdPaletteBuiltInAction::CycleTheme => (
            td_string!(locale, terminal_palette.cycle_theme).to_owned(),
            icondata::LuPalette,
        ),
        CmdPaletteBuiltInAction::CreateProjectSession => (
            td_string!(locale, terminal_palette.new_session).to_owned(),
            icondata::LuPlus,
        ),
        CmdPaletteBuiltInAction::Reconnect => (
            td_string!(locale, terminal_palette.reconnect).to_owned(),
            icondata::LuRefreshCw,
        ),
    }
}

fn cmd_palette_icon(icon_id: &str) -> icondata::Icon {
    PROJECT_ICON_OPTIONS
        .iter()
        .find(|option| option.id == icon_id)
        .map_or(icondata::LuCircleHelp, |option| option.data)
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
enum CmdPaletteActionsMenuError {
    #[error(transparent)]
    Load(#[from] GetCmdPaletteActionsError),
    #[error("expanded command palette action does not exist: {cmd_palette_action_id}")]
    ActionNotFound {
        cmd_palette_action_id: CmdPaletteActionId,
    },
    #[error("command palette menu does not exist: {cmd_palette_menu_id}")]
    MenuNotFound {
        cmd_palette_menu_id: CmdPaletteMenuId,
    },
    #[error(transparent)]
    Items(#[from] RadialMenuItemsError),
    #[error(transparent)]
    Graph(#[from] RadialMenuGraphError),
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        CmdPaletteActionConfiguration, CmdPaletteActionDefinition, CmdPaletteActionText,
        CmdPaletteIcon, CmdPaletteItemLabel, CmdPaletteMenuGraph, ProfileName,
    };

    use super::*;

    fn menu_id(value: i64) -> CmdPaletteMenuId {
        CmdPaletteMenuId::try_new(value).unwrap()
    }

    fn action_id(value: i64) -> CmdPaletteActionId {
        CmdPaletteActionId::try_new(value).unwrap()
    }

    fn label(value: &str) -> CmdPaletteItemLabel {
        CmdPaletteItemLabel::try_new(value).unwrap()
    }

    fn icon(value: &str) -> CmdPaletteIcon {
        CmdPaletteIcon::try_new(value).unwrap()
    }

    fn accepting_action_handlers() -> CmdPaletteActionHandlers {
        CmdPaletteActionHandlers::new(Callback::new(|_| true), Callback::new(|_| true))
    }

    #[test]
    fn expanded_profile_graph_builds_radial_menu_actions() {
        let custom_action = CmdPaletteAction::new(
            action_id(7),
            CmdPaletteActionConfiguration::new(
                label("Clear"),
                icon("eraser"),
                CmdPaletteActionDefinition::Text(CmdPaletteActionText::try_new("clear").unwrap()),
            ),
        );
        let graph = CmdPaletteMenuGraph::try_new(
            menu_id(1),
            vec![
                CmdPaletteMenu::new(
                    menu_id(1),
                    label("Main"),
                    icon("circle-dot"),
                    vec![
                        CmdPaletteMenuTarget::Menu(menu_id(2)),
                        CmdPaletteMenuTarget::BuiltIn(CmdPaletteBuiltInAction::PasteClipboard),
                    ],
                ),
                CmdPaletteMenu::new(
                    menu_id(2),
                    label("Tools"),
                    icon("wrench"),
                    vec![CmdPaletteMenuTarget::CmdPaletteAction(action_id(7))],
                ),
            ],
        )
        .unwrap();
        let cmd_palette = ProfileCmdPalette::try_new(
            ProfileName::try_new("work").unwrap(),
            graph,
            vec![custom_action],
        )
        .unwrap();

        assert!(
            build_radial_menu_graph(&cmd_palette, Locale::en, accepting_action_handlers()).is_ok()
        );
    }

    #[test]
    fn action_handlers_bind_domain_selections_to_ui_behavior() {
        Owner::new().with(|| {
            let available_selection = RwSignal::new(None::<CmdPaletteActionSelection>);
            let activated_selection = RwSignal::new(None::<CmdPaletteActionSelection>);
            let handlers = CmdPaletteActionHandlers::new(
                Callback::new(move |selection| {
                    available_selection.set(Some(selection));
                    true
                }),
                Callback::new(move |selection| {
                    activated_selection.set(Some(selection));
                    true
                }),
            );
            let selection = CmdPaletteActionSelection::BuiltIn(CmdPaletteBuiltInAction::Reconnect);
            let action = handlers.bind(selection.clone());

            assert!(action.is_available());
            assert!(action.activate());
            assert_eq!(available_selection.get_untracked(), Some(selection.clone()));
            assert_eq!(activated_selection.get_untracked(), Some(selection));
        });
    }

    #[test]
    fn built_in_labels_follow_the_active_locale() {
        assert_eq!(
            built_in_presentation(Locale::pt_BR, CmdPaletteBuiltInAction::Reconnect).0,
            "Reconectar"
        );
    }

    #[test]
    fn item_keys_preserve_model_identity() {
        assert_eq!(cmd_palette_menu_key(menu_id(3)), "menu:3");
        assert_eq!(cmd_palette_action_key(action_id(9)), "action:9");
    }
}
