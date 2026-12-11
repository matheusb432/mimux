//! The localized phrases Details counts agents and apps' items with, such as "3 agents and 3 rounds
//! need you" and "1 round waiting".

use leptos_i18n::td_string;
use mimux_i18n::Locale;
use mimux_models::{
    agents::AgentElapsed,
    apps::items::{AppItemCountLabel, AppItemState},
};

use crate::views::agents::agent_labels::elapsed_text;

/// Such as "1 round" or "3 rounds", with the app's nouns, or "items" without them.
pub(crate) fn items_text(
    locale: Locale,
    count: usize,
    label: Option<&AppItemCountLabel>,
) -> String {
    let Some(label) = label else {
        return td_string!(locale, details.items, count = count);
    };
    let noun = if count == 1 {
        label.one.as_ref()
    } else {
        label.other.as_ref()
    };
    td_string!(locale, details.noun_count, count = count, noun = noun)
}

/// Such as "1 agent" or "3 agents".
pub(crate) fn agents_text(locale: Locale, count: usize) -> String {
    td_string!(locale, details.agents, count = count)
}

/// Such as "1 round needs you" or "3 agents and 3 rounds need you", from each counted subject;
/// `None` without any.
pub(crate) fn need_you_text(locale: Locale, subjects: &[(usize, String)]) -> Option<String> {
    let (last, others) = subjects.split_last()?;
    let listed = if others.is_empty() {
        last.1.clone()
    } else {
        let first = others
            .iter()
            .map(|(_, subject)| subject.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        td_string!(
            locale,
            details.subjects_pair,
            first = first,
            second = last.1.as_str()
        )
    };
    // The verb agrees with one thing, and with several.
    let count = if others.is_empty() { last.0 } else { 2 };
    Some(td_string!(
        locale,
        details.need_you,
        count = count,
        subjects = listed
    ))
}

/// How long an item has waited, worked, or been done, such as "waiting 18m".
pub(crate) fn item_since_text(
    locale: Locale,
    state: AppItemState,
    elapsed: AgentElapsed,
) -> String {
    let elapsed = elapsed_text(locale, elapsed);
    match state {
        AppItemState::NeedsYou => td_string!(locale, agents.waiting_for, elapsed = elapsed),
        AppItemState::Working => elapsed,
        AppItemState::Done => td_string!(locale, agents.done_ago, elapsed = elapsed),
    }
}

/// The nouns an app counts its rounds with, for tests of what counts items.
#[cfg(test)]
pub(crate) fn test_rounds() -> AppItemCountLabel {
    use mimux_models::apps::items::AppItemNoun;

    AppItemCountLabel {
        one: AppItemNoun::try_new("round".to_owned()).unwrap(),
        other: AppItemNoun::try_new("rounds".to_owned()).unwrap(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subjects_list_with_a_verb_that_agrees() {
        let locale = Locale::en;
        let subject =
            |count, label: Option<&AppItemCountLabel>| (count, items_text(locale, count, label));
        assert_eq!(
            need_you_text(locale, &[subject(1, Some(&test_rounds()))]).as_deref(),
            Some("1 round needs you")
        );
        assert_eq!(
            need_you_text(locale, &[subject(3, None)]).as_deref(),
            Some("3 items need you")
        );
        assert_eq!(
            need_you_text(
                locale,
                &[
                    (1, agents_text(locale, 1)),
                    subject(1, Some(&test_rounds()))
                ]
            )
            .as_deref(),
            Some("1 agent and 1 round need you")
        );
        assert_eq!(
            need_you_text(
                locale,
                &[
                    (2, agents_text(locale, 2)),
                    subject(3, Some(&test_rounds())),
                    subject(1, None)
                ]
            )
            .as_deref(),
            Some("2 agents, 3 rounds and 1 item need you")
        );
        assert_eq!(need_you_text(locale, &[]), None);
    }
}
