//! Palette vocabulary + fuzzy ranking. App-specific (encodes sapp's sessions,
//! themes, routes); kept out of the pure protocol core in `mod.rs`. Host-tested.

use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};

/// Where a selected palette entry navigates (mapped to `app::Route` by the
/// component — kept abstract here so the core stays web-free).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavTarget {
    Agents,
    TermPicker,
    Settings,
}

/// What selecting a palette entry does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteAction {
    /// Attach to an open/live session by name.
    SwitchSession(String),
    /// Send raw bytes to the active PTY (long-tail control sequences).
    SendBytes(Vec<u8>),
    /// Navigate to an app screen.
    Navigate(NavTarget),
    /// Advance the built-in theme.
    CycleTheme,
    /// Re-establish the active terminal's socket.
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

/// Indices of `entries` matching `query`, best-first. An empty query returns
/// every index in natural (insertion) order.
pub fn fuzzy_filter(query: &str, entries: &[PaletteEntry]) -> Vec<usize> {
    if query.is_empty() {
        return (0..entries.len()).collect();
    }
    let matcher = SkimMatcherV2::default();
    let mut scored: Vec<(usize, i64)> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| matcher.fuzzy_match(&e.label, query).map(|s| (i, s)))
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    scored.into_iter().map(|(i, _)| i).collect()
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
        let es = vec![entry("Settings"), entry("Reconnect")];
        assert_eq!(fuzzy_filter("", &es), vec![0, 1]);
    }

    #[test]
    fn fuzzy_ranks_and_drops_nonmatches() {
        let es = vec![entry("Settings"), entry("New terminal"), entry("Reconnect")];
        let got = fuzzy_filter("set", &es);
        assert_eq!(got.first(), Some(&0)); // "Settings" is the best match
        assert!(!got.contains(&1)); // "New terminal" has no s-e-t subsequence
    }
}
