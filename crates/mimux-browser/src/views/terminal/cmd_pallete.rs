//! Project-selected command-palette state and actions.

use leptos::prelude::*;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    CmdPaletteMenu, CmdPaletteMenuGraph, CmdPaletteMenuId, CmdPaletteMenuTarget, TerminalAction,
    TerminalActionId,
};
use thiserror::Error;

use super::terminal_actions::{
    TerminalActionHandlers,
    api::query::{use_active_command_palette, use_list_terminal_actions},
    cmd_palette_menu_key, terminal_action_icon, terminal_action_key, terminal_action_presentation,
};
use crate::shared::{
    error::log_error,
    ui::radial_menu::{
        RadialMenuAction, RadialMenuGraph, RadialMenuGraphError, RadialMenuItem, RadialMenuItems,
        RadialMenuItemsError, RadialMenuWheel,
        use_radial_menu::{RadialMenuState, use_radial_menu},
    },
};

pub(crate) fn use_terminal_actions_menu(
    action_handlers: TerminalActionHandlers,
) -> RadialMenuState {
    let i18n = use_i18n();
    let graph_resource = use_active_command_palette();
    let actions_resource = use_list_terminal_actions();
    let graph_result = Memo::new_with_compare(
        move |_| {
            let locale = i18n.get_locale();
            match (graph_resource.get(), actions_resource.get()) {
                (Some(Some(Ok(graph))), Some(Ok(actions))) => {
                    build_radial_menu_graph(&graph, &actions, locale, action_handlers).map(Some)
                }
                (Some(Some(Err(error))), _) | (_, Some(Err(error))) => {
                    Err(TerminalActionsMenuError::Load(error))
                }
                _ => Ok(None),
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
    actions: &[TerminalAction],
    locale: Locale,
    action_handlers: TerminalActionHandlers,
) -> Result<RadialMenuGraph, TerminalActionsMenuError> {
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
    actions: &[TerminalAction],
    menu: &CmdPaletteMenu,
    locale: Locale,
    action_handlers: TerminalActionHandlers,
) -> Result<RadialMenuWheel, TerminalActionsMenuError> {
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
    actions: &[TerminalAction],
    target: &CmdPaletteMenuTarget,
    locale: Locale,
    action_handlers: TerminalActionHandlers,
) -> Result<RadialMenuItem, TerminalActionsMenuError> {
    match target {
        CmdPaletteMenuTarget::Action(target) => {
            let selection = actions
                .iter()
                .find(|action| action.id() == *target)
                .cloned()
                .ok_or(TerminalActionsMenuError::ActionNotFound {
                    terminal_action_id: *target,
                })?;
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
                .ok_or(TerminalActionsMenuError::MenuNotFound {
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
enum TerminalActionsMenuError {
    #[error(transparent)]
    Load(#[from] crate::shared::grpc::RequestError),
    #[error("terminal action does not exist: {terminal_action_id}")]
    ActionNotFound {
        terminal_action_id: TerminalActionId,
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
        TerminalAction, TerminalActionConfiguration, TerminalActionDefinition, TerminalActionIcon,
        TerminalActionLabel, TerminalActionText, TerminalBuiltInAction, TerminalTextAction,
    };

    use super::*;

    fn menu_id(value: i64) -> CmdPaletteMenuId {
        CmdPaletteMenuId::try_new(value).unwrap()
    }

    fn action_id(value: i64) -> TerminalActionId {
        TerminalActionId::try_new(value).unwrap()
    }

    fn label(value: &str) -> TerminalActionLabel {
        TerminalActionLabel::try_new(value.to_owned()).unwrap()
    }

    fn icon(value: &str) -> TerminalActionIcon {
        TerminalActionIcon::try_new(value.to_owned()).unwrap()
    }

    fn accepting_action_handlers() -> TerminalActionHandlers {
        TerminalActionHandlers::new(Callback::new(|_| true), Callback::new(|_| true))
    }

    #[test]
    fn profile_graph_and_action_catalog_build_radial_menu_actions() {
        let custom_action = TerminalAction::new(
            action_id(7),
            TerminalActionConfiguration::new(
                Some(label("Clear")),
                icon("eraser"),
                TerminalActionDefinition::Text(TerminalTextAction::new(
                    TerminalActionText::try_new("clear".to_owned()).unwrap(),
                    false,
                )),
            ),
        );
        let graph = CmdPaletteMenuGraph::try_new(
            menu_id(1),
            vec![
                CmdPaletteMenu::try_new(
                    menu_id(1),
                    label("Main"),
                    icon("circle-dot"),
                    vec![
                        CmdPaletteMenuTarget::Menu(menu_id(2)),
                        CmdPaletteMenuTarget::Action(
                            TerminalActionId::try_new(
                                TerminalBuiltInAction::PasteClipboard as i64 + 100,
                            )
                            .unwrap(),
                        ),
                    ],
                )
                .unwrap(),
                CmdPaletteMenu::try_new(
                    menu_id(2),
                    label("Tools"),
                    icon("wrench"),
                    vec![CmdPaletteMenuTarget::Action(action_id(7))],
                )
                .unwrap(),
            ],
        )
        .unwrap();
        assert!(
            build_radial_menu_graph(
                &graph,
                &[
                    custom_action,
                    TerminalAction::new(
                        TerminalActionId::try_new(
                            TerminalBuiltInAction::PasteClipboard as i64 + 100
                        )
                        .unwrap(),
                        TerminalActionConfiguration::with_default_appearance(
                            TerminalActionDefinition::BuiltIn(
                                TerminalBuiltInAction::PasteClipboard
                            )
                        )
                    )
                ],
                Locale::en,
                accepting_action_handlers(),
            )
            .is_ok()
        );
    }
}
