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

    /// The language for a browser whose `Accept-Language` header is `header`: the first range by
    /// weight, ties in order, that names Portuguese or English decides, and English answers
    /// otherwise.
    #[must_use]
    pub fn from_accept_language(header: Option<&str>) -> Self {
        let mut ranges = header
            .unwrap_or_default()
            .split(',')
            .filter_map(|range| {
                let mut parts = range.split(';').map(str::trim);
                let tag = parts.next()?;
                let weight = match parts.find_map(|parameter| parameter.strip_prefix("q=")) {
                    Some(weight) => weight.parse::<f32>().ok()?,
                    None => 1.0,
                };
                let primary = tag.split('-').next()?.to_ascii_lowercase();
                (weight > 0.0).then_some((weight, primary))
            })
            .collect::<Vec<_>>();
        ranges.sort_by(|(left, _), (right, _)| right.total_cmp(left));
        ranges
            .iter()
            .find_map(|(_, primary)| match primary.as_str() {
                "pt" => Some(Self::BrazilianPortuguese),
                "en" => Some(Self::English),
                _ => None,
            })
            .unwrap_or(Self::English)
    }

    /// The language's tag, as a page's `lang` attribute takes it.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::BrazilianPortuguese => "pt-BR",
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

    #[test]
    fn a_browser_gets_the_first_of_portuguese_or_english_it_weighs_highest() {
        for (header, expected) in [
            (
                Some("pt-BR,pt;q=0.9,en;q=0.8"),
                Language::BrazilianPortuguese,
            ),
            (Some("pt-PT"), Language::BrazilianPortuguese),
            (
                Some("fr-FR, pt;q=0.5, en;q=0.4"),
                Language::BrazilianPortuguese,
            ),
            (Some("en;q=0.5, pt-BR;q=0.9"), Language::BrazilianPortuguese),
            (Some("en-US,en;q=0.9,pt-BR;q=0.8"), Language::English),
            (Some("pt;q=0, en"), Language::English),
            (Some("de, fr"), Language::English),
            (Some("pt;q=nonsense"), Language::English),
            (None, Language::English),
        ] {
            assert_eq!(
                Language::from_accept_language(header),
                expected,
                "{header:?}"
            );
        }
    }
}
