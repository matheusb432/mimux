use std::collections::{HashMap, HashSet};

use nutype::nutype;
use thiserror::Error;

use crate::{
    TerminalActionIcon, TerminalActionId, TerminalActionLabel, unknown_entries::UnknownEntries,
};

pub const CMD_PALETTE_MENU_ENTRIES_MAX: usize = 6;

pub const CMD_PALETTE_MENUS_PER_GRAPH_MAX: usize = 64;

#[nutype(
    validate(greater = 0),
    derive(
        FromStr, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display,
    )
)]
pub struct CmdPaletteMenuId(i64);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CmdPaletteMenuTarget {
    Action(TerminalActionId),
    Menu(CmdPaletteMenuId),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteMenu {
    id: CmdPaletteMenuId,
    label: TerminalActionLabel,
    icon: TerminalActionIcon,
    entries: Vec<CmdPaletteMenuTarget>,
}

impl CmdPaletteMenu {
    pub fn try_new(
        id: CmdPaletteMenuId,
        label: TerminalActionLabel,
        icon: TerminalActionIcon,
        entries: Vec<CmdPaletteMenuTarget>,
    ) -> Result<Self, CmdPaletteMenuGraphError> {
        if entries.is_empty() {
            return Err(CmdPaletteMenuGraphError::MenuEmpty { menu_id: id });
        }
        if entries.len() > CMD_PALETTE_MENU_ENTRIES_MAX {
            return Err(CmdPaletteMenuGraphError::TooManyEntries {
                menu_id: id,
                count: entries.len(),
                max: CMD_PALETTE_MENU_ENTRIES_MAX,
            });
        }
        let mut targets = HashSet::with_capacity(entries.len());
        if let Some(target) = entries.iter().find(|target| !targets.insert(**target)) {
            return Err(CmdPaletteMenuGraphError::DuplicateTarget {
                menu_id: id,
                target: *target,
            });
        }
        Ok(Self {
            id,
            label,
            icon,
            entries,
        })
    }

    #[must_use]
    pub const fn id(&self) -> CmdPaletteMenuId {
        self.id
    }

    #[must_use]
    pub fn label(&self) -> &TerminalActionLabel {
        &self.label
    }

    #[must_use]
    pub fn icon(&self) -> &TerminalActionIcon {
        &self.icon
    }

    #[must_use]
    pub fn entries(&self) -> &[CmdPaletteMenuTarget] {
        &self.entries
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteMenuGraph {
    root_menu_id: CmdPaletteMenuId,
    menus: Vec<CmdPaletteMenu>,
}

impl CmdPaletteMenuGraph {
    pub fn try_new(
        root_menu_id: CmdPaletteMenuId,
        menus: Vec<CmdPaletteMenu>,
    ) -> Result<Self, CmdPaletteMenuGraphError> {
        if menus.is_empty() {
            return Err(CmdPaletteMenuGraphError::Empty);
        }
        if menus.len() > CMD_PALETTE_MENUS_PER_GRAPH_MAX {
            return Err(CmdPaletteMenuGraphError::TooManyMenus {
                count: menus.len(),
                max: CMD_PALETTE_MENUS_PER_GRAPH_MAX,
            });
        }

        let mut menu_indices = HashMap::with_capacity(menus.len());
        let mut menu_labels = HashSet::with_capacity(menus.len());
        for (index, menu) in menus.iter().enumerate() {
            validate_menu(menu, index, &mut menu_indices, &mut menu_labels)?;
        }

        if !menu_indices.contains_key(&root_menu_id) {
            return Err(CmdPaletteMenuGraphError::RootNotFound {
                menu_id: root_menu_id,
            });
        }
        for menu in &menus {
            validate_menu_references(menu, &menu_indices)?;
        }

        let mut visiting = HashSet::with_capacity(menus.len());
        let mut visited = HashSet::with_capacity(menus.len());
        visit_menu(
            root_menu_id,
            &menus,
            &menu_indices,
            &mut visiting,
            &mut visited,
        )?;
        if let Some(menu_id) = menus
            .iter()
            .find(|menu| !visited.contains(&menu.id))
            .map(|menu| menu.id)
        {
            return Err(CmdPaletteMenuGraphError::UnreachableMenu { menu_id });
        }

        Ok(Self {
            root_menu_id,
            menus,
        })
    }

    #[must_use]
    pub const fn root_menu_id(&self) -> CmdPaletteMenuId {
        self.root_menu_id
    }

    #[must_use]
    pub fn menus(&self) -> &[CmdPaletteMenu] {
        &self.menus
    }

    /// The graph without the action entries `keep` rejects, the menus that leaves empty, and the
    /// entries that open those menus; `None` when the root menu is left empty.
    #[must_use]
    pub fn retain_actions(&self, keep: impl Fn(TerminalActionId) -> bool) -> Option<Self> {
        let mut menus = self
            .menus
            .iter()
            .map(|menu| {
                let mut menu = menu.clone();
                menu.entries.retain(|entry| match entry {
                    CmdPaletteMenuTarget::Action(action_id) => keep(*action_id),
                    CmdPaletteMenuTarget::Menu(_) => true,
                });
                menu
            })
            .collect::<Vec<_>>();
        // Each pass that continues removes a menu, so the passes end within the menu count.
        loop {
            let empty = menus
                .iter()
                .filter(|menu| menu.entries.is_empty())
                .map(|menu| menu.id)
                .collect::<HashSet<_>>();
            if empty.is_empty() {
                break;
            }
            menus.retain(|menu| !empty.contains(&menu.id));
            for menu in &mut menus {
                menu.entries.retain(|entry| match entry {
                    CmdPaletteMenuTarget::Menu(menu_id) => !empty.contains(menu_id),
                    CmdPaletteMenuTarget::Action(_) => true,
                });
            }
        }
        Self::try_new(self.root_menu_id, menus).ok()
    }
}

fn validate_menu<'a>(
    menu: &'a CmdPaletteMenu,
    index: usize,
    menu_indices: &mut HashMap<CmdPaletteMenuId, usize>,
    menu_labels: &mut HashSet<&'a TerminalActionLabel>,
) -> Result<(), CmdPaletteMenuGraphError> {
    if menu_indices.insert(menu.id, index).is_some() {
        return Err(CmdPaletteMenuGraphError::DuplicateMenu { menu_id: menu.id });
    }
    if !menu_labels.insert(&menu.label) {
        return Err(CmdPaletteMenuGraphError::DuplicateLabel {
            label: menu.label.clone(),
        });
    }

    Ok(())
}

fn validate_menu_references(
    menu: &CmdPaletteMenu,
    menu_indices: &HashMap<CmdPaletteMenuId, usize>,
) -> Result<(), CmdPaletteMenuGraphError> {
    let missing_menu_id = menu.entries.iter().find_map(|target| match target {
        CmdPaletteMenuTarget::Menu(menu_id) if !menu_indices.contains_key(menu_id) => {
            Some(*menu_id)
        }
        CmdPaletteMenuTarget::Action(_) | CmdPaletteMenuTarget::Menu(_) => None,
    });
    if let Some(target_menu_id) = missing_menu_id {
        return Err(CmdPaletteMenuGraphError::TargetMenuNotFound {
            source_menu_id: menu.id,
            target_menu_id,
        });
    }
    Ok(())
}

/// A command menu graph as a client read it, and whether the server sent entries this build does
/// not know, which the graph leaves out.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteMenuGraphRead {
    graph: CmdPaletteMenuGraph,
    unknown_entries: UnknownEntries,
}

impl CmdPaletteMenuGraphRead {
    #[must_use]
    pub const fn new(graph: CmdPaletteMenuGraph, unknown_entries: UnknownEntries) -> Self {
        Self {
            graph,
            unknown_entries,
        }
    }

    #[must_use]
    pub const fn graph(&self) -> &CmdPaletteMenuGraph {
        &self.graph
    }

    #[must_use]
    pub const fn unknown_entries(&self) -> UnknownEntries {
        self.unknown_entries
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteMenuPlacementOption {
    menu_id: CmdPaletteMenuId,
    label: TerminalActionLabel,
    root: bool,
}

impl CmdPaletteMenuPlacementOption {
    #[must_use]
    pub const fn new(menu_id: CmdPaletteMenuId, label: TerminalActionLabel, root: bool) -> Self {
        Self {
            menu_id,
            label,
            root,
        }
    }

    #[must_use]
    pub const fn menu_id(&self) -> CmdPaletteMenuId {
        self.menu_id
    }

    #[must_use]
    pub fn label(&self) -> &TerminalActionLabel {
        &self.label
    }

    #[must_use]
    pub const fn root(&self) -> bool {
        self.root
    }
}

fn visit_menu(
    menu_id: CmdPaletteMenuId,
    menus: &[CmdPaletteMenu],
    menu_indices: &HashMap<CmdPaletteMenuId, usize>,
    visiting: &mut HashSet<CmdPaletteMenuId>,
    visited: &mut HashSet<CmdPaletteMenuId>,
) -> Result<(), CmdPaletteMenuGraphError> {
    if visited.contains(&menu_id) {
        return Ok(());
    }
    if !visiting.insert(menu_id) {
        return Err(CmdPaletteMenuGraphError::Cycle { menu_id });
    }

    let menu = &menus[menu_indices[&menu_id]];
    for target_menu_id in menu.entries.iter().filter_map(|target| match target {
        CmdPaletteMenuTarget::Menu(target_menu_id) => Some(*target_menu_id),
        CmdPaletteMenuTarget::Action(_) => None,
    }) {
        visit_menu(target_menu_id, menus, menu_indices, visiting, visited)?;
    }

    visiting.remove(&menu_id);
    visited.insert(menu_id);
    Ok(())
}

#[derive(Debug, Error)]
pub enum CmdPaletteMenuGraphError {
    #[error("command palette menu graph cannot be empty")]
    Empty,
    #[error("command palette menu graph has {count} menus; maximum is {max}")]
    TooManyMenus { count: usize, max: usize },
    #[error("command palette menu {menu_id} has no entries")]
    MenuEmpty { menu_id: CmdPaletteMenuId },
    #[error("command palette menu {menu_id} has {count} entries; maximum is {max}")]
    TooManyEntries {
        menu_id: CmdPaletteMenuId,
        count: usize,
        max: usize,
    },
    #[error("duplicate command palette menu ID {menu_id}")]
    DuplicateMenu { menu_id: CmdPaletteMenuId },
    #[error("duplicate command palette menu label {label}")]
    DuplicateLabel { label: TerminalActionLabel },
    #[error("command palette menu {menu_id} contains duplicate target {target:?}")]
    DuplicateTarget {
        menu_id: CmdPaletteMenuId,
        target: CmdPaletteMenuTarget,
    },
    #[error("root command palette menu {menu_id} does not exist")]
    RootNotFound { menu_id: CmdPaletteMenuId },
    #[error("command palette menu {source_menu_id} references unknown menu {target_menu_id}")]
    TargetMenuNotFound {
        source_menu_id: CmdPaletteMenuId,
        target_menu_id: CmdPaletteMenuId,
    },
    #[error("command palette menu graph contains a cycle through menu {menu_id}")]
    Cycle { menu_id: CmdPaletteMenuId },
    #[error("command palette menu {menu_id} is unreachable from the root menu")]
    UnreachableMenu { menu_id: CmdPaletteMenuId },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu_id(value: i64) -> CmdPaletteMenuId {
        CmdPaletteMenuId::try_new(value).unwrap()
    }

    fn action_id(value: i64) -> TerminalActionId {
        TerminalActionId::try_new(value).unwrap()
    }

    fn menu(id: i64, label: &str, entries: Vec<CmdPaletteMenuTarget>) -> CmdPaletteMenu {
        CmdPaletteMenu::try_new(
            menu_id(id),
            TerminalActionLabel::try_new(label.to_owned()).unwrap(),
            TerminalActionIcon::try_new("circle-dot".to_owned()).unwrap(),
            entries,
        )
        .unwrap()
    }

    #[test]
    fn retaining_actions_drops_the_menus_left_empty_and_the_entries_that_open_them() {
        let graph = CmdPaletteMenuGraph::try_new(
            menu_id(1),
            vec![
                menu(
                    1,
                    "Main",
                    vec![
                        CmdPaletteMenuTarget::Action(action_id(7)),
                        CmdPaletteMenuTarget::Action(action_id(8)),
                        CmdPaletteMenuTarget::Menu(menu_id(2)),
                    ],
                ),
                menu(2, "Tools", vec![CmdPaletteMenuTarget::Menu(menu_id(3))]),
                menu(3, "Tabs", vec![CmdPaletteMenuTarget::Action(action_id(8))]),
            ],
        )
        .unwrap();

        let retained = graph.retain_actions(|action| action != action_id(8));

        let expected = CmdPaletteMenuGraph::try_new(
            menu_id(1),
            vec![menu(
                1,
                "Main",
                vec![CmdPaletteMenuTarget::Action(action_id(7))],
            )],
        )
        .unwrap();
        assert_eq!(retained, Some(expected));
    }

    #[test]
    fn retaining_actions_is_none_when_the_root_menu_is_left_empty() {
        let graph = CmdPaletteMenuGraph::try_new(
            menu_id(1),
            vec![menu(
                1,
                "Main",
                vec![CmdPaletteMenuTarget::Action(action_id(8))],
            )],
        )
        .unwrap();

        assert_eq!(graph.retain_actions(|_| false), None);
    }
}
