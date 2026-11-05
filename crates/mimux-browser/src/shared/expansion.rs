//! Which entry of a list shows unfolded: one at a time, the first until the user picks another or
//! folds it.

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum Expansion<K> {
    /// The first entry shows unfolded.
    #[default]
    First,
    Chosen(K),
    /// The user folded the unfolded entry, so none shows unfolded.
    Folded,
}

impl<K: PartialEq + Clone> Expansion<K> {
    /// The entry that shows unfolded among `entries`, in their listed order. A chosen entry that
    /// left the list hands over to the first.
    pub(crate) fn expanded<'a>(&self, entries: &'a [K]) -> Option<&'a K> {
        match self {
            Self::Folded => None,
            Self::Chosen(chosen) => entries
                .iter()
                .find(|key| *key == chosen)
                .or_else(|| entries.first()),
            Self::First => entries.first(),
        }
    }

    /// Selecting an entry unfolds it, or folds it when it already shows unfolded.
    #[must_use]
    pub(crate) fn select(&self, key: &K, entries: &[K]) -> Self {
        if self.expanded(entries) == Some(key) {
            Self::Folded
        } else {
            Self::Chosen(key.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_entry_unfolds_until_another_is_selected() {
        let entries = ["a", "b"];
        let expansion = Expansion::First;
        assert_eq!(expansion.expanded(&entries), Some(&"a"));

        let expansion = expansion.select(&"b", &entries);
        assert_eq!(expansion.expanded(&entries), Some(&"b"));
    }

    #[test]
    fn selecting_the_unfolded_entry_folds_it() {
        let entries = ["a", "b"];
        let expansion = Expansion::First.select(&"a", &entries);
        assert_eq!(expansion, Expansion::Folded);
        assert_eq!(expansion.expanded(&entries), None);
    }

    #[test]
    fn a_chosen_entry_that_left_hands_over_to_the_first() {
        let expansion = Expansion::Chosen("b");
        assert_eq!(expansion.expanded(&["a", "c"]), Some(&"a"));
        assert_eq!(expansion.expanded(&[]), None);
    }
}
