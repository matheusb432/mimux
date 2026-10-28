//! Which agent that needs its owner shows its answers: one at a time, the longest waiting until the
//! owner picks another or folds it.

use mimux_models::agents::AgentKey;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) enum AgentExpansion {
    /// The first agent that needs its owner shows its answers.
    #[default]
    First,
    Chosen(AgentKey),
    /// The owner folded the expanded agent, so none shows its answers.
    Folded,
}

impl AgentExpansion {
    /// The agent that shows its answers among `needs_owner`, in their listed order. A chosen
    /// agent that no longer needs its owner hands over to the first.
    pub(super) fn expanded<'a>(&self, needs_owner: &'a [AgentKey]) -> Option<&'a AgentKey> {
        match self {
            Self::Folded => None,
            Self::Chosen(chosen) => needs_owner
                .iter()
                .find(|key| *key == chosen)
                .or_else(|| needs_owner.first()),
            Self::First => needs_owner.first(),
        }
    }

    /// Selecting an agent shows its answers, or folds it when it already shows them.
    pub(super) fn select(&self, key: &AgentKey, needs_owner: &[AgentKey]) -> Self {
        if self.expanded(needs_owner) == Some(key) {
            Self::Folded
        } else {
            Self::Chosen(key.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::agents::AgentConversationId;

    use super::*;

    fn key(conversation: &str) -> AgentKey {
        AgentKey {
            host: None,
            conversation: AgentConversationId::try_new(conversation.to_owned()).unwrap(),
        }
    }

    #[test]
    fn the_longest_waiting_agent_shows_its_answers_until_another_is_selected() {
        let needs_owner = [key("a"), key("b")];
        let expansion = AgentExpansion::First;
        assert_eq!(expansion.expanded(&needs_owner), Some(&key("a")));

        let expansion = expansion.select(&key("b"), &needs_owner);
        assert_eq!(expansion.expanded(&needs_owner), Some(&key("b")));
    }

    #[test]
    fn selecting_the_expanded_agent_folds_it() {
        let needs_owner = [key("a"), key("b")];
        let expansion = AgentExpansion::First.select(&key("a"), &needs_owner);
        assert_eq!(expansion, AgentExpansion::Folded);
        assert_eq!(expansion.expanded(&needs_owner), None);
    }

    #[test]
    fn an_answered_agent_hands_its_answers_to_the_next_that_needs_the_owner() {
        let expansion = AgentExpansion::Chosen(key("b"));
        assert_eq!(expansion.expanded(&[key("a"), key("c")]), Some(&key("a")));
        assert_eq!(expansion.expanded(&[]), None);
    }
}
