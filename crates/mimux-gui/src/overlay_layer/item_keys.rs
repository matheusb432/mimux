//! How the keyboard moves between a panel's items: Up and Down, and Tab and Shift+Tab, step to the
//! previous or next item that acts, wrapping around the ends; Home and End reach the first and
//! last. Enter runs the item, as its button does, and Esc closes the panel.

/// A move between items.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ItemStep {
    Previous,
    Next,
    First,
    Last,
}

/// The item the keyboard reaches from `current` by `step` among items that act where `acting`
/// holds, or none when no item acts.
pub(crate) fn step_item(acting: &[bool], current: Option<usize>, step: ItemStep) -> Option<usize> {
    let count = acting.len();
    let acts = |index: &usize| acting[*index];
    match (step, current) {
        (ItemStep::First, _) | (ItemStep::Next, None) => (0..count).find(acts),
        (ItemStep::Last, _) | (ItemStep::Previous, None) => (0..count).rev().find(acts),
        (ItemStep::Next, Some(current)) => (1..=count)
            .map(|offset| (current + offset) % count)
            .find(acts),
        (ItemStep::Previous, Some(current)) => (1..=count)
            .map(|offset| (current + count - offset % count) % count)
            .find(acts),
    }
}

#[cfg(test)]
mod tests {
    use super::{ItemStep::*, *};

    const ITEMS: [bool; 5] = [true, false, true, true, false];

    #[test]
    fn steps_skip_items_that_do_not_act_and_wrap_around_the_ends() {
        assert_eq!(step_item(&ITEMS, Some(0), Next), Some(2));
        assert_eq!(step_item(&ITEMS, Some(3), Next), Some(0));
        assert_eq!(step_item(&ITEMS, Some(2), Previous), Some(0));
        assert_eq!(step_item(&ITEMS, Some(0), Previous), Some(3));
    }

    #[test]
    fn without_a_current_item_the_steps_start_at_the_matching_end() {
        assert_eq!(step_item(&ITEMS, None, Next), Some(0));
        assert_eq!(step_item(&ITEMS, None, Previous), Some(3));
        assert_eq!(step_item(&ITEMS, Some(2), First), Some(0));
        assert_eq!(step_item(&ITEMS, Some(0), Last), Some(3));
    }

    #[test]
    fn a_lone_item_stays_and_no_acting_item_gives_none() {
        assert_eq!(step_item(&[false, true], Some(1), Next), Some(1));
        assert_eq!(step_item(&[false, true], Some(1), Previous), Some(1));
        assert_eq!(step_item(&[false, false], None, Next), None);
        assert_eq!(step_item(&[], None, Last), None);
    }
}
