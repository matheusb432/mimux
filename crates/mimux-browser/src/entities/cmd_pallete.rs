//! Active-profile command-palette state and actions.

pub(crate) mod api;

use leptos::prelude::*;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    CmdPaletteAction, CmdPaletteActionId, CmdPaletteMenu, CmdPaletteMenuGraph, CmdPaletteMenuId,
    CmdPaletteMenuTarget, TerminalActionTarget,
};
use thiserror::Error;

use self::api::query::{use_active_profile_command_palette, use_list_command_palette_actions};
use super::terminal_actions::{
    TerminalActionHandlers, TerminalActionSelection, cmd_palette_menu_key, terminal_action_icon,
    terminal_action_key, terminal_action_presentation,
};
use crate::shared::{
    error::log_error,
    ui::radial_menu::{
        RadialMenuAction, RadialMenuGraph, RadialMenuGraphError, RadialMenuItem, RadialMenuItems,
        RadialMenuItemsError, RadialMenuWheel,
        use_radial_menu::{RadialMenuState, use_radial_menu},
    },
};

pub(crate) fn use_cmd_palette_actions_menu(
    action_handlers: TerminalActionHandlers,
) -> RadialMenuState {
    let i18n = use_i18n();
    let active_profile_resource = crate::entities::profiles::api::query::use_get_active_profile();
    let graph_resource = use_active_profile_command_palette(active_profile_resource);
    let actions_resource = use_list_command_palette_actions();
    let graph_result = Memo::new_with_compare(
        move |_| {
            let locale = i18n.get_locale();
            match active_profile_resource.get() {
                None | Some(Ok(None)) => Ok(None),
                Some(Err(error)) => Err(CmdPaletteActionsMenuError::Load(error)),
                Some(Ok(Some(_))) => match (graph_resource.get(), actions_resource.get()) {
                    (Some(Some(Ok(graph))), Some(Ok(actions))) => {
                        build_radial_menu_graph(&graph, &actions, locale, action_handlers).map(Some)
                    }
                    (Some(Some(Err(error))), _) | (_, Some(Err(error))) => {
                        Err(CmdPaletteActionsMenuError::Load(error))
                    }
                    _ => Ok(None),
                },
            }
        },
        |_, _| true,
    );
    Effect::new(move |_| {
        if let Err(error) = graph_result.get() {
            log_error("loading command palette radial menu", error);
        }
    });
    let graph = Signal::derive(move || graph_result.get().ok().flatten());

    use_radial_menu(graph)
}

fn build_radial_menu_graph(
    graph: &CmdPaletteMenuGraph,
    actions: &[CmdPaletteAction],
    locale: Locale,
    action_handlers: TerminalActionHandlers,
) -> Result<RadialMenuGraph, CmdPaletteActionsMenuError> {
    let wheels = graph
        .menus()
        .iter()
        .map(|menu| build_radial_menu_wheel(graph, actions, menu, locale, action_handlers))
        .collect::<Result<_, _>>()?;
    Ok(RadialMenuGraph::try_new(
        cmd_palette_menu_key(graph.root_menu_id()),
        wheels,
    )?)
}

fn build_radial_menu_wheel(
    graph: &CmdPaletteMenuGraph,
    actions: &[CmdPaletteAction],
    menu: &CmdPaletteMenu,
    locale: Locale,
    action_handlers: TerminalActionHandlers,
) -> Result<RadialMenuWheel, CmdPaletteActionsMenuError> {
    let items = menu
        .entries()
        .iter()
        .map(|target| build_radial_menu_item(graph, actions, target, locale, action_handlers))
        .collect::<Result<_, _>>()?;
    let items = RadialMenuItems::try_new(items)?;
    Ok(RadialMenuWheel::new(
        cmd_palette_menu_key(menu.id()),
        menu.label().as_ref(),
        terminal_action_icon(menu.icon().as_ref()),
        items,
    ))
}

fn build_radial_menu_item(
    graph: &CmdPaletteMenuGraph,
    actions: &[CmdPaletteAction],
    target: &CmdPaletteMenuTarget,
    locale: Locale,
    action_handlers: TerminalActionHandlers,
) -> Result<RadialMenuItem, CmdPaletteActionsMenuError> {
    match target {
        CmdPaletteMenuTarget::Action(target) => {
            let selection = match target {
                TerminalActionTarget::Custom(cmd_palette_action_id) => {
                    let action = actions
                        .iter()
                        .find(|action| action.id() == *cmd_palette_action_id)
                        .ok_or(CmdPaletteActionsMenuError::ActionNotFound {
                            cmd_palette_action_id: *cmd_palette_action_id,
                        })?;
                    TerminalActionSelection::Custom(action.clone())
                }
                TerminalActionTarget::BuiltIn(action) => TerminalActionSelection::BuiltIn(*action),
            };
            let presentation = terminal_action_presentation(locale, &selection);
            let available_selection = selection.clone();
            let action = RadialMenuAction::new(
                move || action_handlers.is_available(available_selection.clone()),
                move || action_handlers.activate(selection.clone()),
            );
            Ok(RadialMenuItem::action(
                terminal_action_key(*target),
                presentation.label,
                presentation.icon,
                action,
            )
            .with_color(presentation.color))
        }
        CmdPaletteMenuTarget::Menu(cmd_palette_menu_id) => {
            let menu = graph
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
                terminal_action_icon(menu.icon().as_ref()),
                key,
            ))
        }
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
enum CmdPaletteActionsMenuError {
    #[error(transparent)]
    Load(#[from] crate::shared::grpc::RequestError),
    #[error("command palette action does not exist: {cmd_palette_action_id}")]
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
        CmdPaletteAction, CmdPaletteActionConfiguration, CmdPaletteActionDefinition,
        CmdPaletteActionText, CmdPaletteIcon, CmdPaletteItemLabel, CmdPaletteTextAction,
        TerminalBuiltInAction,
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

    fn accepting_action_handlers() -> TerminalActionHandlers {
        TerminalActionHandlers::new(Callback::new(|_| true), Callback::new(|_| true))
    }

    #[test]
    fn profile_graph_and_action_catalog_build_radial_menu_actions() {
        let custom_action = CmdPaletteAction::new(
            action_id(7),
            CmdPaletteActionConfiguration::new(
                Some(label("Clear")),
                icon("eraser"),
                CmdPaletteActionDefinition::Text(CmdPaletteTextAction::new(
                    CmdPaletteActionText::try_new("clear").unwrap(),
                    false,
                )),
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
                        CmdPaletteMenuTarget::Action(TerminalActionTarget::BuiltIn(
                            TerminalBuiltInAction::PasteClipboard,
                        )),
                    ],
                ),
                CmdPaletteMenu::new(
                    menu_id(2),
                    label("Tools"),
                    icon("wrench"),
                    vec![CmdPaletteMenuTarget::Action(TerminalActionTarget::Custom(
                        action_id(7),
                    ))],
                ),
            ],
        )
        .unwrap();
        assert!(
            build_radial_menu_graph(
                &graph,
                &[custom_action],
                Locale::en,
                accepting_action_handlers(),
            )
            .is_ok()
        );
    }
}
