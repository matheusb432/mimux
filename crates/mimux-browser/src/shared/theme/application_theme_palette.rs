//! Application theme identities and persisted identifiers.
//!
//! Built-in colors remain in `app/styles/tailwind.css`; Rust stores stable identifiers only.

use std::{convert::Infallible, fmt, str::FromStr};

/// Built-in application theme selected by a persisted identifier.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ApplicationThemeId {
    #[default]
    Mimux,
    Clay,
    Paper,
    Nocturne,
    Fjord,
}

impl ApplicationThemeId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mimux => "mimux",
            Self::Clay => "clay",
            Self::Paper => "paper",
            Self::Nocturne => "nocturne",
            Self::Fjord => "fjord",
        }
    }

    pub fn from_storage(value: &str) -> Self {
        match value {
            "clay" => Self::Clay,
            "paper" => Self::Paper,
            "nocturne" => Self::Nocturne,
            "fjord" => Self::Fjord,
            _ => Self::Mimux,
        }
    }
}

impl fmt::Display for ApplicationThemeId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for ApplicationThemeId {
    type Err = Infallible;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(Self::from_storage(value))
    }
}

/// A selectable theme with a persisted identifier and display label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeOption {
    pub id: ApplicationThemeId,
    pub label: &'static str,
}

/// Switcher order matching the `[data-theme]` blocks in `app/styles/tailwind.css`.
pub static BUILTINS: [ThemeOption; 5] = [
    ThemeOption {
        id: ApplicationThemeId::Mimux,
        label: "Mimux",
    },
    ThemeOption {
        id: ApplicationThemeId::Clay,
        label: "Clay",
    },
    ThemeOption {
        id: ApplicationThemeId::Paper,
        label: "Paper",
    },
    ThemeOption {
        id: ApplicationThemeId::Nocturne,
        label: "Nocturne",
    },
    ThemeOption {
        id: ApplicationThemeId::Fjord,
        label: "Fjord",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_are_the_five_variants_in_order() {
        let ids: Vec<_> = BUILTINS.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids, ["mimux", "clay", "paper", "nocturne", "fjord"]);
    }

    #[test]
    fn default_id_is_the_first_builtin() {
        assert_eq!(ApplicationThemeId::default(), BUILTINS[0].id);
    }

    #[test]
    fn resolve_theme_id_maps_builtins_to_themselves() {
        assert_eq!(
            ApplicationThemeId::from_storage("paper"),
            ApplicationThemeId::Paper
        );
    }

    #[test]
    fn resolve_theme_id_maps_removed_and_unknown_ids_to_default() {
        for stored in ["slate", "forest", "custom", "", "nope"] {
            assert_eq!(
                ApplicationThemeId::from_storage(stored),
                ApplicationThemeId::default()
            );
        }
    }
}
