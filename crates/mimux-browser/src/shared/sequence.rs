/// Selects which neighbors of an ordered sequence a search visits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SequenceDirection {
    Previous,
    Next,
}

/// Returns the index of the closest item strictly before or after `from` that is available.
pub(crate) fn nearest_available<T>(
    items: &[T],
    from: usize,
    direction: SequenceDirection,
    is_available: impl Fn(&T) -> bool,
) -> Option<usize> {
    match direction {
        SequenceDirection::Previous => items.get(..from)?.iter().rposition(is_available),
        SequenceDirection::Next => {
            let start = from.checked_add(1)?;
            let offset = items.get(start..)?.iter().position(is_available)?;
            Some(start + offset)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SequenceDirection, nearest_available};

    const AVAILABILITY: [bool; 5] = [true, false, true, false, false];

    fn nearest(from: usize, direction: SequenceDirection) -> Option<usize> {
        nearest_available(&AVAILABILITY, from, direction, |available| *available)
    }

    #[test]
    fn search_skips_unavailable_neighbors_without_wrapping() {
        assert_eq!(nearest(3, SequenceDirection::Previous), Some(2));
        assert_eq!(nearest(2, SequenceDirection::Previous), Some(0));
        assert_eq!(nearest(0, SequenceDirection::Previous), None);
        assert_eq!(nearest(1, SequenceDirection::Next), Some(2));
        assert_eq!(nearest(2, SequenceDirection::Next), None);
    }

    #[test]
    fn search_from_outside_the_sequence_finds_nothing() {
        assert_eq!(nearest(9, SequenceDirection::Previous), None);
        assert_eq!(nearest(usize::MAX, SequenceDirection::Next), None);
    }
}
