//! Compile-time translations and endpoint-error presentation for the Mimux client.

include!(concat!(env!("OUT_DIR"), "/i18n/mod.rs"));

pub use i18n::*;
use leptos::prelude::*;
use leptos_i18n::Locale as _;
use mimux_wire::{CreateProfileApiError, GetProfilesApiError};

/// A non-interpolated string in the profile overview.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileOverviewText {
    Title,
    ProfilesEyebrow,
    Loading,
    Retry,
    Empty,
    Active,
    NewProfileEyebrow,
    NewProfileTrigger,
    NewProfileTitle,
    NewProfileDescription,
    Name,
    NamePlaceholder,
    NameAriaLabel,
    Cancel,
    Add,
    BlankName,
}

/// A client-side request failure with no endpoint-specific details.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClientErrorText {
    InvalidRequest,
    Timeout,
    Transport,
    InvalidResponse,
}

/// Provides the locale selected from the browser without persisting it.
#[component]
pub fn MimuxI18nProvider(children: Children) -> impl IntoView {
    let initial_locale = browser_locale();

    view! {
        <I18nSubContextProvider initial_locale=Signal::derive(move || initial_locale)>
            <HtmlLocaleSync />
            {children()}
        </I18nSubContextProvider>
    }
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

fn browser_locale() -> Locale {
    let accepted_languages = leptos::web_sys::window()
        .map(|window| window.navigator().languages())
        .map(|languages| {
            languages
                .iter()
                .filter_map(|language| language.as_string())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    resolve_locale(&accepted_languages)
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

/// Returns a non-interpolated profile-overview string in `locale`.
#[must_use]
pub const fn profile_overview_text(locale: Locale, text: ProfileOverviewText) -> &'static str {
    let keys = locale.get_keys_const().profile_overview();
    match text {
        ProfileOverviewText::Title => keys.title().inner(),
        ProfileOverviewText::ProfilesEyebrow => keys.profiles_eyebrow().inner(),
        ProfileOverviewText::Loading => keys.loading().inner(),
        ProfileOverviewText::Retry => keys.retry().inner(),
        ProfileOverviewText::Empty => keys.empty().inner(),
        ProfileOverviewText::Active => keys.active().inner(),
        ProfileOverviewText::NewProfileEyebrow => keys.new_profile_eyebrow().inner(),
        ProfileOverviewText::NewProfileTrigger => keys.new_profile_trigger().inner(),
        ProfileOverviewText::NewProfileTitle => keys.new_profile_title().inner(),
        ProfileOverviewText::NewProfileDescription => keys.new_profile_description().inner(),
        ProfileOverviewText::Name => keys.name().inner(),
        ProfileOverviewText::NamePlaceholder => keys.name_placeholder().inner(),
        ProfileOverviewText::NameAriaLabel => keys.name_aria_label().inner(),
        ProfileOverviewText::Cancel => keys.cancel().inner(),
        ProfileOverviewText::Add => keys.add().inner(),
        ProfileOverviewText::BlankName => keys.blank_name().inner(),
    }
}

/// Presents the number of projects using `locale`'s plural rules.
#[must_use]
pub fn profile_overview_project_count(locale: Locale, count: usize) -> String {
    if count == 0 {
        td_string!(locale, profile_overview.project_count_empty, count = count)
    } else {
        td_string!(locale, profile_overview.project_count, count = count)
    }
}

/// Presents a successful profile creation.
#[must_use]
pub fn profile_overview_added(locale: Locale, profile_name: &str) -> String {
    td_string!(locale, profile_overview.added, profile_name = profile_name)
}

/// Presents client-side duplicate-name validation.
#[must_use]
pub fn profile_overview_duplicate_name(locale: Locale, profile_name: &str) -> String {
    td_string!(
        locale,
        profile_overview.duplicate_name,
        profile_name = profile_name
    )
}

/// Presents a client-side request failure in `locale`.
#[must_use]
pub const fn client_error_text(locale: Locale, text: ClientErrorText) -> &'static str {
    let keys = locale.get_keys_const().errors().client();
    match text {
        ClientErrorText::InvalidRequest => keys.invalid_request().inner(),
        ClientErrorText::Timeout => keys.timeout().inner(),
        ClientErrorText::Transport => keys.transport().inner(),
        ClientErrorText::InvalidResponse => keys.invalid_response().inner(),
    }
}

/// Presents a `GET /profiles` API error in `locale`.
#[must_use]
pub fn get_profiles_error_message(locale: Locale, error: &GetProfilesApiError) -> String {
    match error {
        GetProfilesApiError::Unexpected => {
            td_string!(locale, errors.get_profiles.unexpected).to_owned()
        }
    }
}

/// Presents a `POST /profiles` API error in `locale`.
#[must_use]
pub fn create_profile_error_message(locale: Locale, error: &CreateProfileApiError) -> String {
    match error {
        CreateProfileApiError::AlreadyExists { profile_name } => td_string!(
            locale,
            errors.create_profile.already_exists,
            profile_name = profile_name.as_str()
        ),
        CreateProfileApiError::Unexpected => {
            td_string!(locale, errors.create_profile.unexpected).to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::ProfileName;
    use mimux_wire::{CreateProfileApiError, GetProfilesApiError};

    use super::{
        Locale, create_profile_error_message, get_profiles_error_message,
        profile_overview_project_count, resolve_locale,
    };

    #[test]
    fn locale_matching_uses_portuguese_and_falls_back_to_english() {
        assert_eq!(resolve_locale(&["pt-BR"]), Locale::pt_BR);
        assert_eq!(resolve_locale(&["pt"]), Locale::pt_BR);
        assert_eq!(resolve_locale(&["pt-PT"]), Locale::pt_BR);
        assert_eq!(resolve_locale(&["es"]), Locale::en);
    }

    #[test]
    fn endpoint_errors_are_presented_in_the_selected_locale() {
        let duplicate = CreateProfileApiError::AlreadyExists {
            profile_name: ProfileName::try_new("trabalho").unwrap(),
        };

        assert_eq!(
            create_profile_error_message(Locale::en, &duplicate),
            "A profile named \"trabalho\" already exists.",
        );
        assert_eq!(
            create_profile_error_message(Locale::pt_BR, &duplicate),
            "Um perfil chamado \"trabalho\" já existe.",
        );
        assert_eq!(
            get_profiles_error_message(Locale::en, &GetProfilesApiError::Unexpected),
            "Profiles could not be loaded. Try again.",
        );
        assert_eq!(
            get_profiles_error_message(Locale::pt_BR, &GetProfilesApiError::Unexpected),
            "Não foi possível carregar os perfis. Tente novamente.",
        );
    }

    #[test]
    fn project_count_uses_each_locales_plural_forms() {
        assert_eq!(profile_overview_project_count(Locale::en, 0), "0 projects",);
        assert_eq!(profile_overview_project_count(Locale::en, 1), "1 project",);
        assert_eq!(profile_overview_project_count(Locale::en, 2), "2 projects",);
        assert_eq!(
            profile_overview_project_count(Locale::pt_BR, 0),
            "0 projetos",
        );
        assert_eq!(
            profile_overview_project_count(Locale::pt_BR, 1),
            "1 projeto",
        );
        assert_eq!(
            profile_overview_project_count(Locale::pt_BR, 2),
            "2 projetos",
        );
    }
}
