use std::collections::HashSet;

use nutype::nutype;
use thiserror::Error;

use crate::TerminalActionId;

pub const TERMINAL_KEYBAR_ACTIONS_MAX: usize = 32;

#[nutype(
    validate(greater = 0),
    derive(
        Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display
    )
)]
pub struct TerminalKeybarId(i64);

#[nutype(sanitize(trim), validate(predicate = |value| !value.is_empty() && value.len() <= 64 && !value.chars().any(char::is_control)), derive(Debug, Clone, PartialEq, Eq, AsRef, Display))]
pub struct TerminalKeybarTitle(String);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalKeybar {
    id: TerminalKeybarId,
    title: TerminalKeybarTitle,
}
impl TerminalKeybar {
    #[must_use]
    pub const fn new(id: TerminalKeybarId, title: TerminalKeybarTitle) -> Self {
        Self { id, title }
    }
    #[must_use]
    pub const fn id(&self) -> TerminalKeybarId {
        self.id
    }
    #[must_use]
    pub const fn title(&self) -> &TerminalKeybarTitle {
        &self.title
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalKeybarConfiguration {
    placements: Vec<TerminalActionId>,
}

impl TerminalKeybarConfiguration {
    pub fn try_new(
        placements: Vec<TerminalActionId>,
    ) -> Result<Self, TerminalKeybarConfigurationError> {
        if placements.len() > TERMINAL_KEYBAR_ACTIONS_MAX {
            return Err(TerminalKeybarConfigurationError::TooManyPlacements {
                count: placements.len(),
                max: TERMINAL_KEYBAR_ACTIONS_MAX,
            });
        }

        let mut unique_targets = HashSet::with_capacity(placements.len());
        if let Some(target) = placements
            .iter()
            .find(|target| !unique_targets.insert(**target))
        {
            return Err(TerminalKeybarConfigurationError::DuplicateTarget { target: *target });
        }

        Ok(Self { placements })
    }

    #[must_use]
    pub fn placements(&self) -> &[TerminalActionId] {
        &self.placements
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum TerminalKeybarConfigurationError {
    #[error("terminal keybar has {count} placements; maximum is {max}")]
    TooManyPlacements { count: usize, max: usize },
    #[error("terminal keybar contains duplicate target {target:?}")]
    DuplicateTarget { target: TerminalActionId },
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keybar_requires_unique_bounded_targets() {
        let custom = TerminalActionId::try_new(1).unwrap();
        assert_eq!(
            TerminalKeybarConfiguration::try_new(vec![custom, custom]),
            Err(TerminalKeybarConfigurationError::DuplicateTarget { target: custom })
        );

        let placements = (1_i64..)
            .take(TERMINAL_KEYBAR_ACTIONS_MAX + 1)
            .map(|id| TerminalActionId::try_new(id).unwrap())
            .collect::<Vec<_>>();
        assert!(matches!(
            TerminalKeybarConfiguration::try_new(placements),
            Err(TerminalKeybarConfigurationError::TooManyPlacements {
                count: 33,
                max: TERMINAL_KEYBAR_ACTIONS_MAX,
            })
        ));
    }
}
