//! Which icons a search shows: those whose ID or label holds its text, within a category.

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum AppearanceIconCategory {
    #[default]
    All,
    Gaming,
    Food,
    Animals,
    Build,
}

impl AppearanceIconCategory {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Gaming,
        Self::Food,
        Self::Animals,
        Self::Build,
    ];

    fn holds(self, id: &str) -> bool {
        let terms: &[&str] = match self {
            Self::All => return true,
            Self::Gaming => &[
                "badge",
                "chess",
                "crosshair",
                "dice",
                "game",
                "goal",
                "joystick",
                "medal",
                "puzzle",
                "shield",
                "sword",
                "target",
                "trophy",
            ],
            Self::Food => &[
                "apple",
                "banana",
                "cake",
                "candy",
                "carrot",
                "cherry",
                "coffee",
                "cookie",
                "cooking",
                "croissant",
                "egg",
                "fish",
                "grape",
                "ice-cream",
                "lemon",
                "milk",
                "pizza",
                "popcorn",
                "salad",
                "sandwich",
                "soup",
                "utensils",
                "wine",
            ],
            Self::Animals => &[
                "bird", "bug", "cat", "chicken", "cow", "dog", "fish", "horse", "paw", "pig",
                "rabbit", "rat", "snail", "squirrel", "turtle", "worm",
            ],
            Self::Build => &[
                "braces",
                "code",
                "component",
                "container",
                "database",
                "git",
                "layers",
                "package",
                "server",
                "settings",
                "terminal",
                "wrench",
            ],
        };
        terms.iter().any(|term| id.contains(term))
    }
}

/// What a search asks for, ignoring case and the space around its text.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AppearanceIconSearch {
    text: String,
    category: AppearanceIconCategory,
}

impl AppearanceIconSearch {
    #[must_use]
    pub fn new(text: &str, category: AppearanceIconCategory) -> Self {
        Self {
            text: text.trim().to_ascii_lowercase(),
            category,
        }
    }

    #[must_use]
    pub fn matches(&self, id: &str, label: &str) -> bool {
        self.category.holds(id)
            && (self.text.is_empty()
                || id.contains(&self.text)
                || label.to_ascii_lowercase().contains(&self.text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance_icons::AppearanceIcon;

    fn found(text: &str, category: AppearanceIconCategory) -> Vec<&'static str> {
        let search = AppearanceIconSearch::new(text, category);
        AppearanceIcon::all()
            .filter(|icon| search.matches(icon.id(), icon.label()))
            .map(AppearanceIcon::id)
            .collect()
    }

    #[test]
    fn text_matches_ids_and_labels_within_the_category() {
        assert!(found("gamepad", AppearanceIconCategory::Gaming).contains(&"gamepad-2"));
        assert_eq!(found("gamepad", AppearanceIconCategory::Food), [""; 0]);
        assert!(found("  Git Branch ", AppearanceIconCategory::All).contains(&"git-branch"));
        assert!(found("escape key", AppearanceIconCategory::All).contains(&"keyboard-escape"));
        assert!(found("", AppearanceIconCategory::Animals).contains(&"cat"));
    }

    #[test]
    fn an_empty_search_shows_the_whole_catalog() {
        assert_eq!(
            found("", AppearanceIconCategory::All).len(),
            AppearanceIcon::all().len()
        );
    }
}
