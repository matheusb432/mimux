//! Pure command-palette vocabulary and fuzzy ranking.

use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};
use models::SessionName;

/// Web-independent navigation target selected by the palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteNavigationTarget {
    TerminalPicker,
    Settings,
}

/// What selecting a palette entry does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteAction {
    /// Switch to a terminal tab by identity.
    SwitchSession(SessionName),
    /// Send raw bytes to the active PTY.
    SendBytes(Vec<u8>),
    /// Navigate to an app screen.
    Navigate(PaletteNavigationTarget),
    /// Advance the built-in theme.
    CycleTheme,
    /// Re-establish the active terminal connection.
    Reconnect,
}

/// Visual grouping for the palette sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteGroup {
    Sessions,
    Keys,
    Actions,
}

/// One palette row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteEntry {
    pub label: String,
    pub group: PaletteGroup,
    pub action: PaletteAction,
}

/// Returns matching entry indices in rank order.
///
/// An empty query preserves insertion order.
pub fn fuzzy_palette_entry_indices(query: &str, entries: &[PaletteEntry]) -> Vec<usize> {
    if query.is_empty() {
        return (0..entries.len()).collect();
    }
    let matcher = SkimMatcherV2::default();
    let mut scored: Vec<(usize, i64)> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            matcher
                .fuzzy_match(&entry.label, query)
                .map(|score| (index, score))
        })
        .collect();
    scored.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(&right.0)));
    scored.into_iter().map(|(index, _)| index).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(label: &str) -> PaletteEntry {
        PaletteEntry {
            label: label.into(),
            group: PaletteGroup::Actions,
            action: PaletteAction::CycleTheme,
        }
    }

    #[test]
    fn fuzzy_empty_query_returns_all_in_order() {
        let entries = vec![entry("Settings"), entry("Reconnect")];
        assert_eq!(fuzzy_palette_entry_indices("", &entries), vec![0, 1]);
    }

    #[test]
    fn fuzzy_ranks_and_drops_nonmatches() {
        let entries = vec![entry("Settings"), entry("New terminal"), entry("Reconnect")];
        let matching_indices = fuzzy_palette_entry_indices("set", &entries);
        assert_eq!(matching_indices.first(), Some(&0));
        assert!(!matching_indices.contains(&1));
    }
}
