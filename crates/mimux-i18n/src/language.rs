use std::{error::Error, fmt};

use leptos::prelude::*;
use leptos_i18n::Locale as _;
use leptos_use_locales::use_locales;

use crate::{I18nSubContextProvider, Locale, use_i18n};

const APPLICATION_LANGUAGE_STORAGE_KEY: &str = "mimux.language";

/// Selects whether Mimux follows browser preferences or an explicit locale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplicationLanguageSelection {
    /// Resolve the active locale from the browser's ordered preferences.
    Browser,
    /// Keep the selected locale independent of browser preference changes.
    Explicit(Locale),
}

/// One supported application language and its native display name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApplicationLanguageOption {
    locale: Locale,
    native_name: &'static str,
}

impl ApplicationLanguageOption {
    const fn new(locale: Locale, native_name: &'static str) -> Self {
        Self {
            locale,
            native_name,
        }
    }

    /// Returns the locale activated by this option.
    #[must_use]
    pub const fn locale(self) -> Locale {
        self.locale
    }

    /// Returns the language name written in that language.
    #[must_use]
    pub const fn native_name(self) -> &'static str {
        self.native_name
    }
}

/// Supported explicit language choices in display order.
pub const APPLICATION_LANGUAGE_OPTIONS: &[ApplicationLanguageOption] = &[
    ApplicationLanguageOption::new(Locale::en, "English"),
    ApplicationLanguageOption::new(Locale::pt_BR, "Português (Brasil)"),
];

/// Reports that browser storage could not persist an application language selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApplicationLanguagePersistenceError;

impl fmt::Display for ApplicationLanguagePersistenceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("browser storage could not persist the application language")
    }
}

impl Error for ApplicationLanguagePersistenceError {}

/// Application-wide language selection and persistence status.
#[derive(Clone, Copy)]
pub struct ApplicationLanguageContext {
    selection: RwSignal<ApplicationLanguageSelection>,
    persistence_unavailable: RwSignal<bool>,
    select: Callback<ApplicationLanguageSelection, Result<(), ApplicationLanguagePersistenceError>>,
}

impl ApplicationLanguageContext {
    /// Returns the selected language source and subscribes to changes.
    #[must_use]
    pub fn selection(self) -> ApplicationLanguageSelection {
        self.selection.get()
    }

    /// Reports whether the latest storage read or write failed and subscribes to changes.
    #[must_use]
    pub fn persistence_unavailable(self) -> bool {
        self.persistence_unavailable.get()
    }

    /// Applies `selection` for this session, then attempts to persist it.
    ///
    /// # Errors
    ///
    /// Returns an error when browser storage cannot save or clear the explicit locale.
    pub fn select(
        self,
        selection: ApplicationLanguageSelection,
    ) -> Result<(), ApplicationLanguagePersistenceError> {
        self.select.run(selection)
    }
}

impl ApplicationLanguageSelection {
    /// Decodes a persisted explicit locale, treating missing and unsupported values as browser
    /// selection without rewriting storage.
    #[must_use]
    pub fn from_persisted_locale(value: Option<&str>) -> Self {
        value
            .and_then(|value| value.parse().ok())
            .map_or(Self::Browser, Self::Explicit)
    }

    /// Returns the locale that should be stored for this selection.
    #[must_use]
    pub const fn persisted_locale(self) -> Option<Locale> {
        match self {
            Self::Browser => None,
            Self::Explicit(locale) => Some(locale),
        }
    }

    /// Resolves the locale represented by this selection.
    #[must_use]
    pub fn resolve<T>(self, accepted_languages: &[T]) -> Locale
    where
        T: AsRef<str>,
    {
        match self {
            Self::Browser => resolve_locale(accepted_languages),
            Self::Explicit(locale) => locale,
        }
    }
}

/// Provides a persisted explicit locale or follows live browser preferences.
#[must_use]
pub fn mimux_i18n_provider(children: Children) -> impl IntoView {
    let browser_languages = use_locales();
    let (initial_selection, initial_persistence_unavailable) =
        load_application_language_selection();
    let initial_locale = initial_selection.resolve(&browser_languages.get_untracked());

    view! {
        <I18nSubContextProvider initial_locale=Signal::derive(move || initial_locale)>
            <ApplicationLanguageContextProvider
                initial_selection
                initial_persistence_unavailable
                browser_languages
            >
                <HtmlLocaleSync />
                {children()}
            </ApplicationLanguageContextProvider>
        </I18nSubContextProvider>
    }
}

#[component]
fn ApplicationLanguageContextProvider(
    initial_selection: ApplicationLanguageSelection,
    initial_persistence_unavailable: bool,
    browser_languages: Signal<Vec<String>>,
    children: Children,
) -> impl IntoView {
    let i18n = use_i18n();
    let selection = RwSignal::new(initial_selection);
    let persistence_unavailable = RwSignal::new(initial_persistence_unavailable);
    let select = Callback::new(move |next_selection| {
        selection.set(next_selection);
        i18n.set_locale(next_selection.resolve(&browser_languages.get_untracked()));

        let result = persist_application_language_selection(next_selection);
        persistence_unavailable.set(result.is_err());
        result
    });
    let context = ApplicationLanguageContext {
        selection,
        persistence_unavailable,
        select,
    };
    provide_context(context);

    Effect::new(move || {
        if selection.get() == ApplicationLanguageSelection::Browser {
            i18n.set_locale(resolve_locale(&browser_languages.get()));
        }
    });

    children()
}

#[component]
fn HtmlLocaleSync() -> impl IntoView {
    let i18n = use_i18n();
    Effect::new(move || {
        let locale = i18n.get_locale();
        if let Some(html) = document().document_element() {
            let _ = html.set_attribute("lang", locale.as_str());
            let _ = html.set_attribute("dir", locale.direction().as_str());
        }
    });
}

fn load_application_language_selection() -> (ApplicationLanguageSelection, bool) {
    match read_persisted_language() {
        Ok(value) => (
            ApplicationLanguageSelection::from_persisted_locale(value.as_deref()),
            false,
        ),
        Err(_) => (ApplicationLanguageSelection::Browser, true),
    }
}

fn read_persisted_language() -> Result<Option<String>, ApplicationLanguagePersistenceError> {
    browser_storage()?
        .get_item(APPLICATION_LANGUAGE_STORAGE_KEY)
        .map_err(|_| ApplicationLanguagePersistenceError)
}

fn persist_application_language_selection(
    selection: ApplicationLanguageSelection,
) -> Result<(), ApplicationLanguagePersistenceError> {
    let storage = browser_storage()?;
    selection.persisted_locale().map_or_else(
        || {
            storage
                .remove_item(APPLICATION_LANGUAGE_STORAGE_KEY)
                .map_err(|_| ApplicationLanguagePersistenceError)
        },
        |locale| {
            storage
                .set_item(APPLICATION_LANGUAGE_STORAGE_KEY, locale.as_str())
                .map_err(|_| ApplicationLanguagePersistenceError)
        },
    )
}

fn browser_storage() -> Result<web_sys::Storage, ApplicationLanguagePersistenceError> {
    leptos::web_sys::window()
        .ok_or(ApplicationLanguagePersistenceError)?
        .local_storage()
        .map_err(|_| ApplicationLanguagePersistenceError)?
        .ok_or(ApplicationLanguagePersistenceError)
}

/// Resolves accepted languages to the supported Mimux locale.
///
/// Any Portuguese locale uses Brazilian Portuguese; unsupported languages use English.
#[must_use]
pub fn resolve_locale<T>(accepted_languages: &[T]) -> Locale
where
    T: AsRef<str>,
{
    let normalized = accepted_languages
        .iter()
        .map(|language| {
            let language = language.as_ref();
            if language.eq_ignore_ascii_case("pt")
                || language
                    .get(..3)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("pt-"))
            {
                "pt-BR".to_owned()
            } else {
                language.to_owned()
            }
        })
        .collect::<Vec<_>>();
    Locale::find_locale(&normalized)
}

#[cfg(test)]
mod tests {
    use leptos_i18n::Locale as _;

    use super::{
        APPLICATION_LANGUAGE_OPTIONS, ApplicationLanguageSelection, Locale, resolve_locale,
    };

    #[test]
    fn locale_matching_uses_portuguese_and_falls_back_to_english() {
        assert_eq!(resolve_locale(&["pt-BR"]), Locale::pt_BR);
        assert_eq!(resolve_locale(&["pt"]), Locale::pt_BR);
        assert_eq!(resolve_locale(&["pt-PT"]), Locale::pt_BR);
        assert_eq!(resolve_locale(&["es"]), Locale::en);
    }

    #[test]
    fn explicit_application_language_overrides_browser_preferences() {
        let selection = ApplicationLanguageSelection::from_persisted_locale(Some("en"));

        assert_eq!(
            selection,
            ApplicationLanguageSelection::Explicit(Locale::en)
        );
        assert_eq!(selection.resolve(&["pt-BR"]), Locale::en);
    }

    #[test]
    fn missing_and_unsupported_persisted_languages_follow_browser_preferences() {
        for persisted in [None, Some("fr")] {
            let selection = ApplicationLanguageSelection::from_persisted_locale(persisted);

            assert_eq!(selection, ApplicationLanguageSelection::Browser);
            assert_eq!(selection.resolve(&["pt-PT"]), Locale::pt_BR);
        }
    }

    #[test]
    fn only_browser_selection_tracks_preference_changes() {
        let browser = ApplicationLanguageSelection::Browser;
        let english = ApplicationLanguageSelection::Explicit(Locale::en);

        assert_eq!(browser.resolve(&["en-US"]), Locale::en);
        assert_eq!(browser.resolve(&["pt-PT"]), Locale::pt_BR);
        assert_eq!(english.resolve(&["en-US"]), Locale::en);
        assert_eq!(english.resolve(&["pt-PT"]), Locale::en);
    }

    #[test]
    fn only_explicit_application_language_has_a_persisted_locale() {
        assert_eq!(
            ApplicationLanguageSelection::Browser.persisted_locale(),
            None
        );
        assert_eq!(
            ApplicationLanguageSelection::Explicit(Locale::pt_BR).persisted_locale(),
            Some(Locale::pt_BR)
        );
    }

    #[test]
    fn application_language_registry_uses_native_names() {
        let languages = APPLICATION_LANGUAGE_OPTIONS
            .iter()
            .map(|option| (option.locale(), option.native_name()))
            .collect::<Vec<_>>();

        assert_eq!(
            languages,
            vec![
                (Locale::en, "English"),
                (Locale::pt_BR, "Português (Brasil)")
            ]
        );
        assert_eq!(APPLICATION_LANGUAGE_OPTIONS.len(), Locale::get_all().len());
    }
}
