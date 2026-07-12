//! The theme registry: stable ids + human labels for the switcher, plus the
//! validated custom-accent type. Colors themselves live in CSS (`styles/tailwind.css`
//! `[data-theme]` blocks on Tailwind ramps); Rust only names the themes and
//! validates the one runtime value (the custom accent). Pure — host-tested.

/// A selectable theme: stable `id` (persisted, matched, and written as the
/// `data-theme` attribute) and a human `label`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeOption {
    pub id: &'static str,
    pub label: &'static str,
}

/// The persisted name of the custom (accent-only) theme.
pub const CUSTOM_ID: &str = "custom";

/// Switcher order; must match the `[data-theme]` blocks in `styles/tailwind.css`.
/// `slate` is first so it is the default fallback.
pub static BUILTINS: [ThemeOption; 4] = [
    ThemeOption {
        id: "slate",
        label: "Slate",
    },
    ThemeOption {
        id: "midnight",
        label: "Midnight",
    },
    ThemeOption {
        id: "carbon",
        label: "Carbon",
    },
    ThemeOption {
        id: "forest",
        label: "Forest",
    },
];

/// The default theme id — the first built-in.
pub const DEFAULT_ID: &str = "slate";

/// The next built-in id after `current`, wrapping the switcher order. A `current`
/// that names no built-in (first-run `""` or [`CUSTOM_ID`]) is treated as
/// [`DEFAULT_ID`], so cycling advances to the second built-in.
pub fn next_builtin(current: &str) -> &'static str {
    let current = if current.is_empty() {
        DEFAULT_ID
    } else {
        current
    };
    let i = BUILTINS.iter().position(|o| o.id == current).unwrap_or(0);
    BUILTINS[(i + 1) % BUILTINS.len()].id
}

/// The `data-theme` value to apply for a persisted name. Built-ins map to
/// themselves; the custom theme (and any unknown id) resolves to [`DEFAULT_ID`]
/// (the slate base), over which a validated custom accent is layered inline.
pub fn resolve_theme_id(name: &str) -> &'static str {
    BUILTINS
        .iter()
        .find(|o| o.id == name)
        .map_or(DEFAULT_ID, |o| o.id)
}

/// A validated `#rrggbb` color (the shape `<input type="color">` emits), so it can
/// never inject malformed CSS. Invalid values fall back to the theme's ramp accent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexColor(String);

impl HexColor {
    /// Parse a `#` followed by exactly six hex digits. `None` for anything else.
    pub fn new(s: &str) -> Option<Self> {
        let b = s.as_bytes();
        let ok = b.len() == 7 && b[0] == b'#' && b[1..].iter().all(u8::is_ascii_hexdigit);
        ok.then(|| Self(s.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_are_the_four_variants_in_order() {
        let ids: Vec<_> = BUILTINS.iter().map(|o| o.id).collect();
        assert_eq!(ids, ["slate", "midnight", "carbon", "forest"]);
    }

    #[test]
    fn default_id_is_the_first_builtin() {
        assert_eq!(DEFAULT_ID, BUILTINS[0].id);
    }

    #[test]
    fn next_builtin_wraps_the_switcher_order() {
        assert_eq!(next_builtin("slate"), "midnight");
        assert_eq!(next_builtin("forest"), "slate");
    }

    #[test]
    fn next_builtin_treats_empty_and_non_builtin_as_default() {
        assert_eq!(next_builtin(""), "midnight");
        assert_eq!(next_builtin(CUSTOM_ID), "midnight");
        assert_eq!(next_builtin("bogus"), "midnight");
    }

    #[test]
    fn resolve_theme_id_maps_builtins_to_themselves() {
        assert_eq!(resolve_theme_id("carbon"), "carbon");
    }

    #[test]
    fn resolve_theme_id_maps_custom_and_unknown_to_default() {
        assert_eq!(resolve_theme_id(CUSTOM_ID), DEFAULT_ID);
        assert_eq!(resolve_theme_id(""), DEFAULT_ID);
        assert_eq!(resolve_theme_id("nope"), DEFAULT_ID);
    }

    #[test]
    fn hexcolor_accepts_six_digit_hex_and_lowercases() {
        assert_eq!(HexColor::new("#34D399").unwrap().as_str(), "#34d399");
    }

    #[test]
    fn hexcolor_rejects_malformed() {
        assert!(HexColor::new("34d399").is_none());
        assert!(HexColor::new("#34d39").is_none());
        assert!(HexColor::new("#34g399").is_none());
        assert!(HexColor::new("").is_none());
    }
}
