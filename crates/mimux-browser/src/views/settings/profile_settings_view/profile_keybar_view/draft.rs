use mimux_models::{PROFILE_KEYBAR_ACTIONS_MAX, ProfileKeybarConfiguration, TerminalActionTarget};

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
    configuration: ProfileKeybarConfiguration,
}

impl KeybarDraft {
    pub(super) const fn new(configuration: ProfileKeybarConfiguration) -> Self {
        Self { configuration }
    }

    pub(super) const fn configuration(&self) -> &ProfileKeybarConfiguration {
        &self.configuration
    }

    pub(super) fn placements(&self) -> &[TerminalActionTarget] {
        self.configuration.placements()
    }

    pub(super) fn is_full(&self) -> bool {
        self.placements().len() >= PROFILE_KEYBAR_ACTIONS_MAX
    }

    pub(super) fn add(&mut self, target: TerminalActionTarget) -> Result<(), KeybarDraftError> {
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

    pub(super) fn remove(&mut self, target: TerminalActionTarget) -> Result<(), KeybarDraftError> {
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
        target: TerminalActionTarget,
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

    fn replace(&mut self, placements: Vec<TerminalActionTarget>) -> Result<(), KeybarDraftError> {
        self.configuration = ProfileKeybarConfiguration::try_new(placements)
            .map_err(|_| KeybarDraftError::Invalid)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{CmdPaletteActionId, TerminalBuiltInAction};

    use super::*;

    fn built_in(action: TerminalBuiltInAction) -> TerminalActionTarget {
        TerminalActionTarget::BuiltIn(action)
    }

    fn draft(placements: Vec<TerminalActionTarget>) -> KeybarDraft {
        KeybarDraft::new(ProfileKeybarConfiguration::try_new(placements).unwrap())
    }

    #[test]
    fn draft_adds_reorders_and_removes_unique_placements() {
        let escape = built_in(TerminalBuiltInAction::Escape);
        let paste = built_in(TerminalBuiltInAction::PasteClipboard);
        let custom = TerminalActionTarget::Custom(CmdPaletteActionId::try_new(7).unwrap());
        let mut draft = draft(vec![escape, paste]);

        assert_eq!(draft.add(custom), Ok(()));
        assert_eq!(draft.add(custom), Err(KeybarDraftError::Duplicate));
        assert_eq!(draft.move_target(custom, MoveDirection::Up), Ok(()));
        assert_eq!(draft.placements(), &[escape, custom, paste]);
        assert_eq!(draft.remove(custom), Ok(()));
        assert_eq!(draft.placements(), &[escape, paste]);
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
