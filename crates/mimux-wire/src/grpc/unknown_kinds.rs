//! Decoding of lists a client reads from a server that can be newer than its build.
//!
//! A newer server can send an enum value or a oneof field this build does not know. Message
//! decoders that the server also runs on requests reject such values; the response decoders here
//! keep the rest of the list and set the unknown entry aside, so one newer entry leaves an older
//! client's other entries working.

use std::collections::HashSet;

use mimux_models::{
    CmdPaletteMenu, CmdPaletteMenuGraph, CmdPaletteMenuGraphRead, CmdPaletteMenuId,
    CmdPaletteMenuTarget, TerminalAction, TerminalActionCatalog, TerminalActionConfiguration,
    TerminalActionDefinition, TerminalActionIcon, TerminalActionLabel, TerminalActionText,
    TerminalKeyCombination, TerminalKeyCombinationKey, TerminalTextAction,
    UnsupportedTerminalAction, unknown_entries::UnknownEntries,
};

use super::{DecodeModelError, decode_action_id, decode_built_in_action, decode_keypress_modifier};
use crate::pb;

/// A decoded value whose kind this build knows, or the error naming the kind it does not know.
pub(super) enum KindRead<T> {
    Known(T),
    Unknown(DecodeModelError),
}

impl<T> KindRead<T> {
    /// The value, or the unknown kind as an error, for decoders that reject unknown kinds.
    pub(super) fn known(self) -> Result<T, DecodeModelError> {
        match self {
            Self::Known(value) => Ok(value),
            Self::Unknown(error) => Err(error),
        }
    }

    pub(super) fn into_option(self) -> Option<T> {
        match self {
            Self::Known(value) => Some(value),
            Self::Unknown(_) => None,
        }
    }
}

pub(super) fn read_terminal_action_definition(
    definition: pb::TerminalActionDefinition,
) -> Result<KindRead<TerminalActionDefinition>, DecodeModelError> {
    use pb::terminal_action_definition::Value;

    // Protobuf decodes a oneof field this build does not know as an absent value.
    let Some(value) = definition.value else {
        return Ok(KindRead::Unknown(DecodeModelError::MissingField(
            "terminal_action_definition.value",
        )));
    };
    let definition = match value {
        Value::KeyCombination(keys) => {
            // A key or modifier this build cannot parse can be one a newer server added.
            let Ok(key) = keys.key.parse::<TerminalKeyCombinationKey>() else {
                return Ok(KindRead::Unknown(DecodeModelError::InvalidField(
                    "terminal_key_combination.key",
                )));
            };
            if keys.modifier.is_some_and(|modifier| {
                pb::TerminalKeyCombinationModifier::try_from(modifier).is_err()
            }) {
                return Ok(KindRead::Unknown(DecodeModelError::UnknownEnum(
                    "terminal_key_combination.modifier",
                )));
            }
            TerminalActionDefinition::KeyCombination(
                TerminalKeyCombination::try_new(
                    key,
                    keys.modifier.map(decode_keypress_modifier).transpose()?,
                )
                .map_err(|_| DecodeModelError::InvalidField("terminal_key_combination"))?,
            )
        }
        Value::Text(text) => TerminalActionDefinition::Text(TerminalTextAction::new(
            TerminalActionText::try_new(text.text)
                .map_err(|_| DecodeModelError::InvalidField("terminal_action_definition.text"))?,
            text.submit,
        )),
        Value::BuiltIn(action) => {
            const FIELD: &str = "terminal_action_definition.built_in";
            if pb::TerminalBuiltInAction::try_from(action).is_err() {
                return Ok(KindRead::Unknown(DecodeModelError::UnknownEnum(FIELD)));
            }
            TerminalActionDefinition::BuiltIn(decode_built_in_action(action, FIELD)?)
        }
    };
    Ok(KindRead::Known(definition))
}

pub(super) fn read_command_palette_menu_target(
    target: pb::CommandPaletteMenuTarget,
) -> Result<KindRead<CmdPaletteMenuTarget>, DecodeModelError> {
    use pb::command_palette_menu_target::Value;

    let Some(value) = target.value else {
        return Ok(KindRead::Unknown(DecodeModelError::MissingField(
            "command_palette_menu.entries.value",
        )));
    };
    let target = match value {
        Value::TerminalActionId(action_id) => CmdPaletteMenuTarget::Action(decode_action_id(
            action_id,
            "command_palette_menu.entries.terminal_action_id",
        )?),
        Value::CommandPaletteMenuId(menu_id) => {
            CmdPaletteMenuTarget::Menu(CmdPaletteMenuId::try_new(menu_id).map_err(|_| {
                DecodeModelError::InvalidField(
                    "command_palette_menu.entries.command_palette_menu_id",
                )
            })?)
        }
    };
    Ok(KindRead::Known(target))
}

/// Lists an action of an unknown kind as unsupported, keeping its appearance when that decodes.
impl TryFrom<pb::ListTerminalActionsResponse> for TerminalActionCatalog {
    type Error = DecodeModelError;

    fn try_from(response: pb::ListTerminalActionsResponse) -> Result<Self, Self::Error> {
        let mut supported = Vec::with_capacity(response.actions.len());
        let mut unsupported = Vec::new();
        for action in response.actions {
            let id = decode_action_id(
                action.terminal_action_id,
                "terminal_action.terminal_action_id",
            )?;
            let configuration = action.configuration.ok_or(DecodeModelError::MissingField(
                "terminal_action.configuration",
            ))?;
            let definition = configuration
                .definition
                .ok_or(DecodeModelError::MissingField("terminal_action.definition"))?;
            match read_terminal_action_definition(definition)? {
                KindRead::Known(definition) => {
                    let appearance = configuration
                        .appearance
                        .map(TryInto::try_into)
                        .transpose()?;
                    supported.push(TerminalAction::new(
                        id,
                        TerminalActionConfiguration::with_default_appearance(definition)
                            .with_appearance(appearance),
                    ));
                }
                KindRead::Unknown(_) => {
                    let appearance = configuration
                        .appearance
                        .and_then(|appearance| appearance.try_into().ok());
                    unsupported.push(UnsupportedTerminalAction::new(id, appearance));
                }
            }
        }
        Ok(Self::new(supported, unsupported))
    }
}

struct MenuRead {
    id: CmdPaletteMenuId,
    label: TerminalActionLabel,
    icon: TerminalActionIcon,
    entries: Vec<CmdPaletteMenuTarget>,
    unknown_entries: UnknownEntries,
}

/// Leaves out menu entries of an unknown kind, then each menu that leaves empty and the entries
/// that open it, and records that it left entries out.
impl TryFrom<pb::GetCommandPaletteMenuGraphResponse> for CmdPaletteMenuGraphRead {
    type Error = DecodeModelError;

    fn try_from(response: pb::GetCommandPaletteMenuGraphResponse) -> Result<Self, Self::Error> {
        let graph = response
            .command_palette
            .ok_or(DecodeModelError::MissingField("command_palette"))?;
        let root_menu_id =
            CmdPaletteMenuId::try_new(graph.root_command_palette_menu_id).map_err(|_| {
                DecodeModelError::InvalidField(
                    "profile_command_palette.root_command_palette_menu_id",
                )
            })?;
        let mut menus = graph
            .menus
            .into_iter()
            .map(read_menu)
            .collect::<Result<Vec<_>, _>>()?;
        let unknown_entries = menus.iter().fold(UnknownEntries::Absent, |left_out, menu| {
            left_out.or(menu.unknown_entries)
        });
        prune_empty_menus(&mut menus);
        let menus = menus
            .into_iter()
            .map(|menu| CmdPaletteMenu::try_new(menu.id, menu.label, menu.icon, menu.entries))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| DecodeModelError::InvalidField("command_palette_menu.entries"))?;
        let graph = CmdPaletteMenuGraph::try_new(root_menu_id, menus)
            .map_err(|_| DecodeModelError::InvalidField("profile_command_palette.menus"))?;
        Ok(Self::new(graph, unknown_entries))
    }
}

fn read_menu(menu: pb::CommandPaletteMenu) -> Result<MenuRead, DecodeModelError> {
    let mut entries = Vec::with_capacity(menu.entries.len());
    let mut unknown_entries = UnknownEntries::Absent;
    for entry in menu.entries {
        match read_command_palette_menu_target(entry)? {
            KindRead::Known(entry) => entries.push(entry),
            KindRead::Unknown(_) => unknown_entries = UnknownEntries::LeftOut,
        }
    }
    Ok(MenuRead {
        id: CmdPaletteMenuId::try_new(menu.command_palette_menu_id).map_err(|_| {
            DecodeModelError::InvalidField("command_palette_menu.command_palette_menu_id")
        })?,
        label: TerminalActionLabel::try_new(menu.label)
            .map_err(|_| DecodeModelError::InvalidField("command_palette_menu.label"))?,
        icon: TerminalActionIcon::try_new(menu.icon)
            .map_err(|_| DecodeModelError::InvalidField("command_palette_menu.icon"))?,
        entries,
        unknown_entries,
    })
}

fn prune_empty_menus(menus: &mut Vec<MenuRead>) {
    // Each pass that continues removes a menu, so the passes end within the menu count.
    loop {
        let empty = menus
            .iter()
            .filter(|menu| menu.entries.is_empty())
            .map(|menu| menu.id)
            .collect::<HashSet<_>>();
        if empty.is_empty() {
            return;
        }
        menus.retain(|menu| !empty.contains(&menu.id));
        for menu in menus.iter_mut() {
            menu.entries.retain(|entry| match entry {
                CmdPaletteMenuTarget::Menu(menu_id) => !empty.contains(menu_id),
                CmdPaletteMenuTarget::Action(_) => true,
            });
        }
    }
}

#[cfg(test)]
mod tests;
