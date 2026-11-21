use mimux_models::{
    CmdPaletteMenu, CmdPaletteMenuGraph, CmdPaletteMenuGraphRead, CmdPaletteMenuId,
    CmdPaletteMenuTarget, TerminalActionAppearance, TerminalActionCatalog,
    TerminalActionConfiguration, TerminalActionIcon, TerminalActionId, TerminalActionLabel,
    UnsupportedTerminalAction, unknown_entries::UnknownEntries,
};

use crate::{grpc::DecodeModelError, pb};

const BUILT_IN_UNKNOWN_TO_THIS_BUILD: i32 = 9_999;

fn action_id(value: i64) -> TerminalActionId {
    TerminalActionId::try_new(value).unwrap()
}

fn menu_id(value: i64) -> CmdPaletteMenuId {
    CmdPaletteMenuId::try_new(value).unwrap()
}

fn label(value: &str) -> TerminalActionLabel {
    TerminalActionLabel::try_new(value.to_owned()).unwrap()
}

fn icon(value: &str) -> TerminalActionIcon {
    TerminalActionIcon::try_new(value.to_owned()).unwrap()
}

fn listed_action(
    id: i64,
    appearance: Option<pb::TerminalActionAppearance>,
    value: Option<pb::terminal_action_definition::Value>,
) -> pb::TerminalAction {
    pb::TerminalAction {
        terminal_action_id: id,
        configuration: Some(pb::TerminalActionConfiguration {
            appearance,
            definition: Some(pb::TerminalActionDefinition { value }),
        }),
    }
}

fn built_in(value: i32) -> pb::terminal_action_definition::Value {
    pb::terminal_action_definition::Value::BuiltIn(value)
}

fn appearance(label: &str, icon: &str) -> pb::TerminalActionAppearance {
    pb::TerminalActionAppearance {
        label: Some(label.to_owned()),
        icon: icon.to_owned(),
        color: None,
    }
}

#[test]
fn action_list_keeps_every_other_action_when_one_has_an_unknown_built_in() {
    let response = pb::ListTerminalActionsResponse {
        actions: vec![
            listed_action(
                1,
                None,
                Some(built_in(pb::TerminalBuiltInAction::Escape.into())),
            ),
            listed_action(
                2,
                Some(appearance("pwf", "list-todo")),
                Some(built_in(BUILT_IN_UNKNOWN_TO_THIS_BUILD)),
            ),
            listed_action(
                3,
                None,
                Some(pb::terminal_action_definition::Value::Text(
                    pb::TerminalTextAction {
                        text: "git status".to_owned(),
                        submit: true,
                    },
                )),
            ),
        ],
    };

    let catalog = TerminalActionCatalog::try_from(response).unwrap();

    let supported = catalog
        .supported()
        .iter()
        .map(mimux_models::TerminalAction::id)
        .collect::<Vec<_>>();
    assert_eq!(supported, [action_id(1), action_id(3)]);
    assert_eq!(
        catalog.unsupported(),
        [UnsupportedTerminalAction::new(
            action_id(2),
            Some(TerminalActionAppearance::new(
                Some(label("pwf")),
                icon("list-todo"),
                None
            )),
        )]
    );
}

#[test]
fn action_list_lists_an_unknown_definition_kind_as_unsupported_without_an_unreadable_appearance() {
    let response = pb::ListTerminalActionsResponse {
        actions: vec![listed_action(
            4,
            Some(appearance("Future", "Not An Icon")),
            None,
        )],
    };

    let catalog = TerminalActionCatalog::try_from(response).unwrap();

    assert_eq!(
        catalog,
        TerminalActionCatalog::new(
            Vec::new(),
            vec![UnsupportedTerminalAction::new(action_id(4), None)]
        )
    );
}

#[test]
fn action_list_lists_a_key_combination_with_an_unknown_key_or_modifier_as_unsupported() {
    let key_combination = |key: &str, modifier| {
        Some(pb::terminal_action_definition::Value::KeyCombination(
            pb::TerminalKeyCombination {
                key: key.to_owned(),
                modifier,
            },
        ))
    };
    let response = pb::ListTerminalActionsResponse {
        actions: vec![
            listed_action(5, None, key_combination("key_from_a_newer_server", None)),
            listed_action(6, None, key_combination("c", Some(99))),
            listed_action(
                7,
                None,
                key_combination(
                    "c",
                    Some(pb::TerminalKeyCombinationModifier::Control.into()),
                ),
            ),
        ],
    };

    let catalog = TerminalActionCatalog::try_from(response).unwrap();

    let supported = catalog
        .supported()
        .iter()
        .map(mimux_models::TerminalAction::id)
        .collect::<Vec<_>>();
    assert_eq!(supported, [action_id(7)]);
    assert_eq!(
        catalog.unsupported(),
        [
            UnsupportedTerminalAction::new(action_id(5), None),
            UnsupportedTerminalAction::new(action_id(6), None),
        ]
    );
}

#[test]
fn action_configuration_decode_rejects_an_unknown_built_in() {
    let configuration = pb::TerminalActionConfiguration {
        appearance: None,
        definition: Some(pb::TerminalActionDefinition {
            value: Some(built_in(BUILT_IN_UNKNOWN_TO_THIS_BUILD)),
        }),
    };

    assert_eq!(
        TerminalActionConfiguration::try_from(configuration),
        Err(DecodeModelError::UnknownEnum(
            "terminal_action_definition.built_in"
        ))
    );
}

fn menu(
    id: i64,
    label: &str,
    entries: Vec<pb::CommandPaletteMenuTarget>,
) -> pb::CommandPaletteMenu {
    pb::CommandPaletteMenu {
        command_palette_menu_id: id,
        label: label.to_owned(),
        icon: "circle-dot".to_owned(),
        entries,
    }
}

fn action_entry(id: i64) -> pb::CommandPaletteMenuTarget {
    pb::CommandPaletteMenuTarget {
        value: Some(pb::command_palette_menu_target::Value::TerminalActionId(id)),
    }
}

fn submenu_entry(id: i64) -> pb::CommandPaletteMenuTarget {
    pb::CommandPaletteMenuTarget {
        value: Some(pb::command_palette_menu_target::Value::CommandPaletteMenuId(id)),
    }
}

fn unknown_entry() -> pb::CommandPaletteMenuTarget {
    pb::CommandPaletteMenuTarget { value: None }
}

fn graph_with_unknown_entries() -> pb::CommandPaletteMenuGraph {
    pb::CommandPaletteMenuGraph {
        root_command_palette_menu_id: 1,
        menus: vec![
            menu(
                1,
                "Main",
                vec![action_entry(5), unknown_entry(), submenu_entry(2)],
            ),
            menu(2, "Newer", vec![unknown_entry()]),
        ],
    }
}

#[test]
fn menu_graph_response_leaves_out_unknown_entries_and_the_menus_they_empty() {
    let response = pb::GetCommandPaletteMenuGraphResponse {
        command_palette: Some(graph_with_unknown_entries()),
    };

    let read = CmdPaletteMenuGraphRead::try_from(response).unwrap();

    let expected = CmdPaletteMenuGraph::try_new(
        menu_id(1),
        vec![
            CmdPaletteMenu::try_new(
                menu_id(1),
                label("Main"),
                icon("circle-dot"),
                vec![CmdPaletteMenuTarget::Action(action_id(5))],
            )
            .unwrap(),
        ],
    )
    .unwrap();
    assert_eq!(
        read,
        CmdPaletteMenuGraphRead::new(expected, UnknownEntries::LeftOut)
    );
}

#[test]
fn menu_graph_response_without_unknown_entries_records_none_left_out() {
    let response = pb::GetCommandPaletteMenuGraphResponse {
        command_palette: Some(pb::CommandPaletteMenuGraph {
            root_command_palette_menu_id: 1,
            menus: vec![menu(1, "Main", vec![action_entry(5)])],
        }),
    };

    let read = CmdPaletteMenuGraphRead::try_from(response).unwrap();

    assert_eq!(read.unknown_entries(), UnknownEntries::Absent);
}

#[test]
fn menu_graph_decode_rejects_an_unknown_entry() {
    assert_eq!(
        CmdPaletteMenuGraph::try_from(graph_with_unknown_entries()),
        Err(DecodeModelError::MissingField(
            "command_palette_menu.entries.value"
        ))
    );
}
