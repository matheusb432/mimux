//! Application theme identities and persisted identifiers.
//!
//! Built-in colors remain in `app/styles/tailwind.css`; Rust stores stable identifiers only.

/// A selectable theme with a persisted identifier and display label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeOption {
    pub id: &'static str,
    pub label: &'static str,
}

/// Switcher order matching the `[data-theme]` blocks in `app/styles/tailwind.css`.
pub static BUILTINS: [ThemeOption; 5] = [
    ThemeOption {
        id: "mimux",
        label: "Mimux",
    },
    ThemeOption {
        id: "clay",
        label: "Clay",
    },
    ThemeOption {
        id: "paper",
        label: "Paper",
    },
    ThemeOption {
        id: "nocturne",
        label: "Nocturne",
    },
    ThemeOption {
        id: "fjord",
        label: "Fjord",
    },
];

/// Identifier of the first built-in theme.
pub const DEFAULT_ID: &str = "mimux";

/// Returns the next built-in identifier, wrapping at the end.
///
/// Unknown identifiers are treated as [`DEFAULT_ID`].
pub fn next_builtin(current: &str) -> &'static str {
    let current = if current.is_empty() {
        DEFAULT_ID
    } else {
        current
    };
    let i = BUILTINS.iter().position(|o| o.id == current).unwrap_or(0);
    BUILTINS[(i + 1) % BUILTINS.len()].id
}

/// Resolves a persisted name to a built-in `data-theme` value.
pub fn resolve_theme_id(name: &str) -> &'static str {
    BUILTINS
        .iter()
        .find(|o| o.id == name)
        .map_or(DEFAULT_ID, |o| o.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_are_the_five_variants_in_order() {
        let ids: Vec<_> = BUILTINS.iter().map(|o| o.id).collect();
        assert_eq!(ids, ["mimux", "clay", "paper", "nocturne", "fjord"]);
    }

    #[test]
    fn default_id_is_the_first_builtin() {
        assert_eq!(DEFAULT_ID, BUILTINS[0].id);
    }

    #[test]
    fn next_builtin_wraps_the_switcher_order() {
        assert_eq!(next_builtin("mimux"), "clay");
        assert_eq!(next_builtin("fjord"), "mimux");
    }

    #[test]
    fn next_builtin_treats_empty_and_non_builtin_as_default() {
        assert_eq!(next_builtin(""), "clay");
        assert_eq!(next_builtin("custom"), "clay");
        assert_eq!(next_builtin("bogus"), "clay");
    }

    #[test]
    fn resolve_theme_id_maps_builtins_to_themselves() {
        assert_eq!(resolve_theme_id("paper"), "paper");
    }

    #[test]
    fn resolve_theme_id_maps_removed_and_unknown_ids_to_default() {
        assert_eq!(resolve_theme_id("slate"), DEFAULT_ID);
        assert_eq!(resolve_theme_id("forest"), DEFAULT_ID);
        assert_eq!(resolve_theme_id("custom"), DEFAULT_ID);
        assert_eq!(resolve_theme_id(""), DEFAULT_ID);
        assert_eq!(resolve_theme_id("nope"), DEFAULT_ID);
    }
}
