use slint::SelectBundledTranslationError;

/// A language the app's screens speak.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Language {
    English,
    BrazilianPortuguese,
}

impl Language {
    /// The language for a device set to the language with the given ISO 639-1 code, as Android's
    /// configuration reports it: Portuguese of any country gets the app's only Portuguese, and
    /// every other language English.
    #[must_use]
    pub fn from_device_language(code: Option<&str>) -> Self {
        match code {
            Some("pt") => Self::BrazilianPortuguese,
            _ => Self::English,
        }
    }

    /// Shows every window's text in this language from now on; Slint accepts it only once the
    /// first window exists.
    pub fn select(self) -> Result<(), SelectBundledTranslationError> {
        slint::select_bundled_translation(self.bundled_translation())
    }

    /// The folder under `lang/` that holds this language's translation; the empty name selects
    /// the English source text.
    const fn bundled_translation(self) -> &'static str {
        match self {
            Self::English => "",
            Self::BrazilianPortuguese => "pt_BR",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Language;

    #[test]
    fn only_a_portuguese_device_gets_brazilian_portuguese() {
        assert_eq!(
            Language::from_device_language(Some("pt")),
            Language::BrazilianPortuguese
        );
        for code in [Some("en"), Some("es"), None] {
            assert_eq!(
                Language::from_device_language(code),
                Language::English,
                "{code:?}"
            );
        }
    }
}
