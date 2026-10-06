use std::collections::HashSet;

use mimux_models::{
    CMD_PALETTE_MENU_ENTRIES_MAX, CMD_PALETTE_MENUS_PER_GRAPH_MAX, CmdPaletteMenu,
    CmdPaletteMenuGraph, CmdPaletteMenuId, CmdPaletteMenuTarget, TerminalActionIcon,
    TerminalActionLabel,
};

fn menu_with_replacement(
    menu: &CmdPaletteMenu,
    menu_id: CmdPaletteMenuId,
    entries: &[CmdPaletteMenuTarget],
) -> Result<CmdPaletteMenu, CommandPaletteDraftError> {
    if menu.id() == menu_id {
        CmdPaletteMenu::try_new(
            menu.id(),
            menu.label().clone(),
            menu.icon().clone(),
            entries.to_vec(),
        )
        .map_err(|_| CommandPaletteDraftError::InvalidGraph)
    } else {
        Ok(menu.clone())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MoveDirection {
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CommandPaletteDraftError {
    MenuNotFound,
    TargetNotFound,
    MenuFull,
    MenuLimit,
    DuplicateTarget,
    DuplicateMenuLabel,
    MenuIdentityExhausted,
    LastEntry,
    InvalidGraph,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CommandPaletteDraft {
    graph: CmdPaletteMenuGraph,
}

impl CommandPaletteDraft {
    pub(super) const fn new(graph: CmdPaletteMenuGraph) -> Self {
        Self { graph }
    }

    pub(super) const fn graph(&self) -> &CmdPaletteMenuGraph {
        &self.graph
    }

    pub(super) const fn root_menu_id(&self) -> CmdPaletteMenuId {
        self.graph.root_menu_id()
    }

    pub(super) fn find_menu(&self, menu_id: CmdPaletteMenuId) -> Option<&CmdPaletteMenu> {
        self.graph.menus().iter().find(|menu| menu.id() == menu_id)
    }

    pub(super) fn contains_menu_label(&self, label: &TerminalActionLabel) -> bool {
        self.graph.menus().iter().any(|menu| menu.label() == label)
    }

    pub(super) fn can_create_submenu(&self, parent_menu_id: CmdPaletteMenuId) -> bool {
        self.graph.menus().len() < CMD_PALETTE_MENUS_PER_GRAPH_MAX
            && self
                .find_menu(parent_menu_id)
                .is_some_and(|menu| menu.entries().len() < CMD_PALETTE_MENU_ENTRIES_MAX)
    }

    pub(super) fn add_target(
        &mut self,
        menu_id: CmdPaletteMenuId,
        target: CmdPaletteMenuTarget,
    ) -> Result<(), CommandPaletteDraftError> {
        let menu = self.require_menu(menu_id)?;
        if menu.entries().len() >= CMD_PALETTE_MENU_ENTRIES_MAX {
            return Err(CommandPaletteDraftError::MenuFull);
        }
        if menu.entries().contains(&target) {
            return Err(CommandPaletteDraftError::DuplicateTarget);
        }

        let mut entries = menu.entries().to_vec();
        entries.push(target);
        self.replace_menu_entries(menu_id, &entries)
    }

    pub(super) fn move_target(
        &mut self,
        menu_id: CmdPaletteMenuId,
        target: &CmdPaletteMenuTarget,
        direction: MoveDirection,
    ) -> Result<(), CommandPaletteDraftError> {
        let menu = self.require_menu(menu_id)?;
        let mut entries = menu.entries().to_vec();
        let index = entries
            .iter()
            .position(|entry| entry == target)
            .ok_or(CommandPaletteDraftError::TargetNotFound)?;
        let target_index = match direction {
            MoveDirection::Up => index.saturating_sub(1),
            MoveDirection::Down => index.saturating_add(1).min(entries.len().saturating_sub(1)),
        };
        entries.swap(index, target_index);
        self.replace_menu_entries(menu_id, &entries)
    }

    pub(super) fn remove_target(
        &mut self,
        menu_id: CmdPaletteMenuId,
        target: &CmdPaletteMenuTarget,
    ) -> Result<(), CommandPaletteDraftError> {
        let menu = self.require_menu(menu_id)?;
        let mut entries = menu.entries().to_vec();
        let index = entries
            .iter()
            .position(|entry| entry == target)
            .ok_or(CommandPaletteDraftError::TargetNotFound)?;
        if entries.len() == 1 {
            return Err(CommandPaletteDraftError::LastEntry);
        }
        entries.remove(index);

        let menus = self.menus_with_replacement(menu_id, &entries)?;
        let reachable_menu_ids = reachable_menu_ids(self.graph.root_menu_id(), &menus);
        let menus = menus
            .into_iter()
            .filter(|menu| reachable_menu_ids.contains(&menu.id()))
            .collect();
        self.replace_graph(menus)
    }

    pub(super) fn create_submenu(
        &mut self,
        parent_menu_id: CmdPaletteMenuId,
        label: TerminalActionLabel,
        icon: TerminalActionIcon,
        first_target: CmdPaletteMenuTarget,
    ) -> Result<CmdPaletteMenuId, CommandPaletteDraftError> {
        let mut parent_entries = self.require_menu(parent_menu_id)?.entries().to_vec();
        if parent_entries.len() >= CMD_PALETTE_MENU_ENTRIES_MAX {
            return Err(CommandPaletteDraftError::MenuFull);
        }
        if self.graph.menus().len() >= CMD_PALETTE_MENUS_PER_GRAPH_MAX {
            return Err(CommandPaletteDraftError::MenuLimit);
        }
        if self.contains_menu_label(&label) {
            return Err(CommandPaletteDraftError::DuplicateMenuLabel);
        }

        let menu_id = self.next_menu_id()?;
        parent_entries.push(CmdPaletteMenuTarget::Menu(menu_id));
        let mut menus = self.menus_with_replacement(parent_menu_id, &parent_entries)?;
        menus.push(
            CmdPaletteMenu::try_new(menu_id, label, icon, vec![first_target])
                .map_err(|_| CommandPaletteDraftError::InvalidGraph)?,
        );
        self.replace_graph(menus)?;
        Ok(menu_id)
    }

    fn next_menu_id(&self) -> Result<CmdPaletteMenuId, CommandPaletteDraftError> {
        let value = self
            .graph
            .menus()
            .iter()
            .map(CmdPaletteMenu::id)
            .map(|menu_id| *menu_id.as_ref())
            .max()
            .and_then(|value| value.checked_add(1))
            .ok_or(CommandPaletteDraftError::MenuIdentityExhausted)?;
        CmdPaletteMenuId::try_new(value)
            .map_err(|_| CommandPaletteDraftError::MenuIdentityExhausted)
    }

    fn require_menu(
        &self,
        menu_id: CmdPaletteMenuId,
    ) -> Result<&CmdPaletteMenu, CommandPaletteDraftError> {
        self.find_menu(menu_id)
            .ok_or(CommandPaletteDraftError::MenuNotFound)
    }

    fn replace_menu_entries(
        &mut self,
        menu_id: CmdPaletteMenuId,
        entries: &[CmdPaletteMenuTarget],
    ) -> Result<(), CommandPaletteDraftError> {
        let menus = self.menus_with_replacement(menu_id, entries)?;
        self.replace_graph(menus)
    }

    fn menus_with_replacement(
        &self,
        menu_id: CmdPaletteMenuId,
        entries: &[CmdPaletteMenuTarget],
    ) -> Result<Vec<CmdPaletteMenu>, CommandPaletteDraftError> {
        self.graph
            .menus()
            .iter()
            .map(|menu| menu_with_replacement(menu, menu_id, entries))
            .collect()
    }

    fn replace_graph(
        &mut self,
        menus: Vec<CmdPaletteMenu>,
    ) -> Result<(), CommandPaletteDraftError> {
        self.graph = CmdPaletteMenuGraph::try_new(self.graph.root_menu_id(), menus)
            .map_err(|_| CommandPaletteDraftError::InvalidGraph)?;
        Ok(())
    }
}

fn reachable_menu_ids(
    root_menu_id: CmdPaletteMenuId,
    menus: &[CmdPaletteMenu],
) -> HashSet<CmdPaletteMenuId> {
    let mut reachable = HashSet::with_capacity(menus.len());
    let mut pending = vec![root_menu_id];
    while let Some(menu_id) = pending.pop() {
        if !reachable.insert(menu_id) {
            continue;
        }
        let Some(menu) = menus.iter().find(|menu| menu.id() == menu_id) else {
            continue;
        };
        pending.extend(menu.entries().iter().filter_map(|target| match target {
            CmdPaletteMenuTarget::Menu(menu_id) => Some(*menu_id),
            CmdPaletteMenuTarget::Action(_) => None,
        }));
    }
    reachable
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        TerminalActionIcon, TerminalActionId, TerminalActionLabel, TerminalBuiltInAction,
    };

    use super::*;

    fn menu_id(value: i64) -> CmdPaletteMenuId {
        CmdPaletteMenuId::try_new(value).unwrap()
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

    fn built_in(action: TerminalBuiltInAction) -> CmdPaletteMenuTarget {
        CmdPaletteMenuTarget::Action(TerminalActionId::try_new(action as i64 + 100).unwrap())
    }

    fn nested_draft() -> CommandPaletteDraft {
        CommandPaletteDraft::new(
            CmdPaletteMenuGraph::try_new(
                menu_id(1),
                vec![
                    menu(
                        1,
                        "Main",
                        vec![
                            CmdPaletteMenuTarget::Menu(menu_id(2)),
                            built_in(TerminalBuiltInAction::PasteClipboard),
                            built_in(TerminalBuiltInAction::OpenSettings),
                        ],
                    ),
                    menu(
                        2,
                        "Tools",
                        vec![built_in(TerminalBuiltInAction::CycleTheme)],
                    ),
                ],
            )
            .unwrap(),
        )
    }

    #[test]
    fn targets_move_within_their_menu() {
        let mut draft = nested_draft();
        let settings = built_in(TerminalBuiltInAction::OpenSettings);

        draft
            .move_target(menu_id(1), &settings, MoveDirection::Up)
            .unwrap();

        assert_eq!(
            draft.graph().menus()[0].entries(),
            [
                CmdPaletteMenuTarget::Menu(menu_id(2)),
                settings,
                built_in(TerminalBuiltInAction::PasteClipboard),
            ]
        );
    }

    #[test]
    fn add_rejects_duplicates_and_the_menu_limit() {
        let mut draft = nested_draft();
        assert_eq!(
            draft.add_target(menu_id(1), built_in(TerminalBuiltInAction::OpenSettings),),
            Err(CommandPaletteDraftError::DuplicateTarget)
        );

        let full_entries = TerminalBuiltInAction::COMMAND_PALETTE_DEFAULTS
            .into_iter()
            .chain([TerminalBuiltInAction::Escape])
            .map(built_in)
            .collect();
        let mut full = CommandPaletteDraft::new(
            CmdPaletteMenuGraph::try_new(menu_id(1), vec![menu(1, "Main", full_entries)]).unwrap(),
        );
        assert_eq!(
            full.graph().menus()[0].entries().len(),
            CMD_PALETTE_MENU_ENTRIES_MAX
        );
        assert_eq!(
            full.add_target(menu_id(1), built_in(TerminalBuiltInAction::Tab),),
            Err(CommandPaletteDraftError::MenuFull)
        );
    }

    #[test]
    fn removing_a_submenu_prunes_its_unreachable_graph() {
        let mut draft = nested_draft();

        draft
            .remove_target(menu_id(1), &CmdPaletteMenuTarget::Menu(menu_id(2)))
            .unwrap();

        assert_eq!(draft.graph().menus().len(), 1);
        assert_eq!(draft.graph().menus()[0].id(), menu_id(1));
    }

    #[test]
    fn removing_a_menus_last_entry_is_rejected() {
        let mut draft = nested_draft();

        assert_eq!(
            draft.remove_target(menu_id(2), &built_in(TerminalBuiltInAction::CycleTheme),),
            Err(CommandPaletteDraftError::LastEntry)
        );
        assert_eq!(draft, nested_draft());
    }

    #[test]
    fn removing_an_unknown_target_reports_the_missing_target() {
        let mut draft = nested_draft();

        assert_eq!(
            draft.remove_target(menu_id(2), &built_in(TerminalBuiltInAction::PasteClipboard),),
            Err(CommandPaletteDraftError::TargetNotFound)
        );
        assert_eq!(draft, nested_draft());
    }

    #[test]
    fn creating_a_submenu_atomically_places_a_nonempty_nested_menu() {
        let mut draft = nested_draft();
        let first_target = built_in(TerminalBuiltInAction::PasteClipboard);

        let created_menu_id = draft
            .create_submenu(
                menu_id(2),
                TerminalActionLabel::try_new("Git tools".to_owned()).unwrap(),
                TerminalActionIcon::try_new("folder-tree".to_owned()).unwrap(),
                first_target,
            )
            .unwrap();

        assert_eq!(created_menu_id, menu_id(3));
        assert_eq!(
            draft.find_menu(menu_id(2)).unwrap().entries(),
            [
                built_in(TerminalBuiltInAction::CycleTheme),
                CmdPaletteMenuTarget::Menu(created_menu_id),
            ]
        );
        let created_menu = draft.find_menu(created_menu_id).unwrap();
        assert_eq!(created_menu.label().as_ref(), "Git tools");
        assert_eq!(created_menu.icon().as_ref(), "folder-tree");
        assert_eq!(created_menu.entries(), [first_target]);
    }

    #[test]
    fn duplicate_submenu_labels_are_rejected_without_mutating_the_graph() {
        let mut draft = nested_draft();

        assert_eq!(
            draft.create_submenu(
                menu_id(1),
                TerminalActionLabel::try_new("Tools".to_owned()).unwrap(),
                TerminalActionIcon::try_new("folder-tree".to_owned()).unwrap(),
                built_in(TerminalBuiltInAction::PasteClipboard),
            ),
            Err(CommandPaletteDraftError::DuplicateMenuLabel)
        );
        assert_eq!(draft, nested_draft());
    }
}
