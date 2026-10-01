use mimux_models::{TERMINAL_KEYBAR_ACTIONS_MAX, TerminalActionId, TerminalKeybarConfiguration};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MoveDirection {
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum KeybarDraftError {
    Full,
    Duplicate,
    Missing,
    MoveUnavailable,
    Invalid,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct KeybarDraft {
    configuration: TerminalKeybarConfiguration,
}

impl KeybarDraft {
    pub(super) const fn new(configuration: TerminalKeybarConfiguration) -> Self {
        Self { configuration }
    }

    pub(super) const fn configuration(&self) -> &TerminalKeybarConfiguration {
        &self.configuration
    }

    pub(super) fn placements(&self) -> &[TerminalActionId] {
        self.configuration.placements()
    }

    pub(super) fn is_full(&self) -> bool {
        self.placements().len() >= TERMINAL_KEYBAR_ACTIONS_MAX
    }

    pub(super) fn add(&mut self, target: TerminalActionId) -> Result<(), KeybarDraftError> {
        if self.placements().contains(&target) {
            return Err(KeybarDraftError::Duplicate);
        }
        if self.is_full() {
            return Err(KeybarDraftError::Full);
        }
        let mut placements = self.placements().to_vec();
        placements.push(target);
        self.replace(placements)
    }

    pub(super) fn remove(&mut self, target: TerminalActionId) -> Result<(), KeybarDraftError> {
        let mut placements = self.placements().to_vec();
        let index = placements
            .iter()
            .position(|candidate| *candidate == target)
            .ok_or(KeybarDraftError::Missing)?;
        placements.remove(index);
        self.replace(placements)
    }

    pub(super) fn move_target(
        &mut self,
        target: TerminalActionId,
        direction: MoveDirection,
    ) -> Result<(), KeybarDraftError> {
        let mut placements = self.placements().to_vec();
        let index = placements
            .iter()
            .position(|candidate| *candidate == target)
            .ok_or(KeybarDraftError::Missing)?;
        let destination = match direction {
            MoveDirection::Up if index > 0 => index - 1,
            MoveDirection::Down if index + 1 < placements.len() => index + 1,
            MoveDirection::Up | MoveDirection::Down => {
                return Err(KeybarDraftError::MoveUnavailable);
            }
        };
        placements.swap(index, destination);
        self.replace(placements)
    }

    pub(super) fn move_to(
        &mut self,
        target: TerminalActionId,
        destination: usize,
    ) -> Result<(), KeybarDraftError> {
        let mut placements = self.placements().to_vec();
        if destination >= placements.len() {
            return Err(KeybarDraftError::MoveUnavailable);
        }
        let index = placements
            .iter()
            .position(|candidate| *candidate == target)
            .ok_or(KeybarDraftError::Missing)?;
        let action = placements.remove(index);
        placements.insert(destination, action);
        self.replace(placements)
    }

    fn replace(&mut self, placements: Vec<TerminalActionId>) -> Result<(), KeybarDraftError> {
        self.configuration = TerminalKeybarConfiguration::try_new(placements)
            .map_err(|_| KeybarDraftError::Invalid)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{TerminalActionId, TerminalBuiltInAction};

    use super::*;

    fn built_in(action: TerminalBuiltInAction) -> TerminalActionId {
        TerminalActionId::try_new(action as i64 + 100).unwrap()
    }

    fn draft(placements: Vec<TerminalActionId>) -> KeybarDraft {
        KeybarDraft::new(TerminalKeybarConfiguration::try_new(placements).unwrap())
    }

    #[test]
    fn draft_adds_reorders_and_removes_unique_placements() {
        let escape = built_in(TerminalBuiltInAction::Escape);
        let paste = built_in(TerminalBuiltInAction::PasteClipboard);
        let custom = TerminalActionId::try_new(7).unwrap();
        let mut draft = draft(vec![escape, paste]);

        assert_eq!(draft.add(custom), Ok(()));
        assert_eq!(draft.add(custom), Err(KeybarDraftError::Duplicate));
        assert_eq!(draft.move_target(custom, MoveDirection::Up), Ok(()));
        assert_eq!(draft.placements(), &[escape, custom, paste]);
        assert_eq!(draft.remove(custom), Ok(()));
        assert_eq!(draft.placements(), &[escape, paste]);
    }

    #[test]
    fn direct_moves_preserve_other_items_and_reject_out_of_bounds_destinations() {
        let first = built_in(TerminalBuiltInAction::Escape);
        let second = built_in(TerminalBuiltInAction::PasteClipboard);
        let third = TerminalActionId::try_new(7).unwrap();
        let mut draft = draft(vec![first, second, third]);
        assert_eq!(draft.move_to(first, 2), Ok(()));
        assert_eq!(draft.placements(), &[second, third, first]);
        assert_eq!(draft.move_to(first, 0), Ok(()));
        assert_eq!(draft.placements(), &[first, second, third]);
        assert_eq!(
            draft.move_to(first, 3),
            Err(KeybarDraftError::MoveUnavailable)
        );
        assert_eq!(draft.placements(), &[first, second, third]);
    }

    #[test]
    fn movement_at_an_edge_is_rejected_without_mutation() {
        let escape = built_in(TerminalBuiltInAction::Escape);
        let mut draft = draft(vec![escape]);

        assert_eq!(
            draft.move_target(escape, MoveDirection::Up),
            Err(KeybarDraftError::MoveUnavailable)
        );
        assert_eq!(draft.placements(), &[escape]);
    }
}
