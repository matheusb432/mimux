use std::collections::{HashMap, HashSet};

use nutype::nutype;
use thiserror::Error;

use crate::{TerminalActionIcon, TerminalActionId, TerminalActionLabel};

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
