//! Project-selected command-palette state and actions.

use leptos::prelude::*;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    CmdPaletteMenu, CmdPaletteMenuGraph, CmdPaletteMenuId, CmdPaletteMenuTarget,
    TerminalActionCatalog, TerminalActionId,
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
                    build_radial_menu_graph(graph.graph(), &actions, locale, action_handlers)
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

/// Builds the menu without the actions this build cannot run, such as a newer built-in, and the
/// submenus that leaves empty; `None` when nothing in the menu remains.
fn build_radial_menu_graph(
    graph: &CmdPaletteMenuGraph,
    actions: &TerminalActionCatalog,
    locale: Locale,
    action_handlers: TerminalActionHandlers,
) -> Result<Option<RadialMenuGraph>, TerminalActionsMenuError> {
    let Some(graph) =
        graph.retain_actions(|action_id| actions.find_unsupported(action_id).is_none())
    else {
        return Ok(None);
    };
    let wheels = graph
        .menus()
        .iter()
        .map(|menu| build_radial_menu_wheel(&graph, actions, menu, locale, action_handlers))
        .collect::<Result<_, _>>()?;
    Ok(Some(RadialMenuGraph::try_new(
        cmd_palette_menu_key(graph.root_menu_id()),
        wheels,
    )?))
}

fn build_radial_menu_wheel(
    graph: &CmdPaletteMenuGraph,
    actions: &TerminalActionCatalog,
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
    actions: &TerminalActionCatalog,
    target: &CmdPaletteMenuTarget,
    locale: Locale,
    action_handlers: TerminalActionHandlers,
) -> Result<RadialMenuItem, TerminalActionsMenuError> {
    match target {
        CmdPaletteMenuTarget::Action(target) => {
            let selection = actions.find_supported(*target).cloned().ok_or(
                TerminalActionsMenuError::ActionNotFound {
                    terminal_action_id: *target,
                },
            )?;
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
        UnsupportedTerminalAction,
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
                &TerminalActionCatalog::new(
                    vec![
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
                    Vec::new(),
                ),
                Locale::en,
                accepting_action_handlers(),
            )
            .is_ok()
        );
    }

    fn menu_with_an_unsupported_action() -> CmdPaletteMenuGraph {
        CmdPaletteMenuGraph::try_new(
            menu_id(1),
            vec![
                CmdPaletteMenu::try_new(
                    menu_id(1),
                    label("Main"),
                    icon("circle-dot"),
                    vec![
                        CmdPaletteMenuTarget::Action(action_id(7)),
                        CmdPaletteMenuTarget::Action(action_id(8)),
                        CmdPaletteMenuTarget::Menu(menu_id(2)),
                    ],
                )
                .unwrap(),
                CmdPaletteMenu::try_new(
                    menu_id(2),
                    label("Tools"),
                    icon("wrench"),
                    vec![CmdPaletteMenuTarget::Action(action_id(8))],
                )
                .unwrap(),
            ],
        )
        .unwrap()
    }

    fn clear_action() -> TerminalAction {
        TerminalAction::new(
            action_id(7),
            TerminalActionConfiguration::new(
                Some(label("Clear")),
                icon("eraser"),
                TerminalActionDefinition::Text(TerminalTextAction::new(
                    TerminalActionText::try_new("clear".to_owned()).unwrap(),
                    false,
                )),
            ),
        )
    }

    #[test]
    fn radial_menu_leaves_out_an_unsupported_action_and_keeps_the_rest() {
        let actions = TerminalActionCatalog::new(
            vec![clear_action()],
            vec![UnsupportedTerminalAction::new(action_id(8), None)],
        );

        let graph = build_radial_menu_graph(
            &menu_with_an_unsupported_action(),
            &actions,
            Locale::en,
            accepting_action_handlers(),
        );

        assert!(matches!(graph, Ok(Some(_))));
    }

    #[test]
    fn radial_menu_reports_an_action_the_server_did_not_list() {
        let actions = TerminalActionCatalog::new(vec![clear_action()], Vec::new());

        let graph = build_radial_menu_graph(
            &menu_with_an_unsupported_action(),
            &actions,
            Locale::en,
            accepting_action_handlers(),
        );

        assert_eq!(
            graph.err(),
            Some(TerminalActionsMenuError::ActionNotFound {
                terminal_action_id: action_id(8),
            })
        );
    }
}
