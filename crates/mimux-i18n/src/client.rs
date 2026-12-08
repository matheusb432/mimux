//! Leptos integration and translated client presentation.

use std::{error::Error, fmt};

include!(concat!(env!("OUT_DIR"), "/i18n/mod.rs"));

pub use i18n::*;
use leptos::prelude::*;
use leptos_i18n::Locale as _;
use leptos_use_locales::use_locales;
use mimux_models::{
    REMOTE_HOST_WAKE_DURATION_USUAL, REMOTE_HOST_WAKE_WAIT_MAX, RemoteHostPowerDown,
    RemoteHostShutdownKind, RemoteHostSleepReason, RemoteHostTime, RemoteHostUnavailable,
    RemoteHostUnavailableCause, RemoteHostWakeProgress, RemoteHostWakeRefusal,
    connections::client_event::{
        ClientEventKind, GatewayMoveCause, LoggedSeverity, SessionClose, SessionOpenInterruption,
        SessionOpenStage, TerminalFailureCause, TerminalOpenStage,
    },
    sleep_hold::SleepHolds,
};
use mimux_wire::{
    pb::{ErrorDetail, ErrorReason},
    terminal::TerminalRejection,
};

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

/// Presents the number of projects using `locale`'s plural rules.
#[must_use]
pub fn profile_picker_project_count(locale: Locale, count: usize) -> String {
    if count == 0 {
        td_string!(locale, profile_picker.project_count_empty, count = count)
    } else {
        td_string!(locale, profile_picker.project_count, count = count)
    }
}

/// Presents a successful profile creation.
#[must_use]
pub fn profile_create_added(locale: Locale, profile_name: &str) -> String {
    td_string!(locale, profile_create.added, profile_name = profile_name)
}

/// Presents client-side duplicate-name validation.
#[must_use]
pub fn profile_create_duplicate_name(locale: Locale, profile_name: &str) -> String {
    td_string!(
        locale,
        profile_create.duplicate_name,
        profile_name = profile_name
    )
}

/// Presents a profile-listing RPC error in `locale`.
#[must_use]
pub fn list_profiles_error_message(locale: Locale, _: &ErrorDetail) -> String {
    td_string!(locale, errors.api.list_profiles.unexpected).to_owned()
}

/// Presents a profile-creation RPC error in `locale`.
#[must_use]
pub fn create_profile_error_message(locale: Locale, error: &ErrorDetail) -> String {
    if error_reason(error) == ErrorReason::ProfileAppearancesExhausted {
        return td_string!(locale, profile_appearance.exhausted).to_owned();
    }
    if error_reason(error) == ErrorReason::ProfileAlreadyExists
        && let Some(profile_name) = error.profile_name.as_deref()
    {
        return td_string!(
            locale,
            errors.api.create_profile.already_exists,
            profile_name = profile_name
        );
    }
    td_string!(locale, errors.api.create_profile.unexpected).to_owned()
}

/// Presents a managed-project listing RPC error in `locale`.
#[must_use]
pub fn list_projects_error_message(locale: Locale, _: &ErrorDetail) -> String {
    td_string!(locale, errors.api.list_projects.unavailable).to_owned()
}

/// Presents a managed-project creation RPC error in `locale`.
#[must_use]
pub fn create_project_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::ProjectMetadataConflict => {
            td_string!(locale, errors.api.create_project.conflict).to_owned()
        }
        ErrorReason::ProfileNotFound | ErrorReason::ProfileProjectLimitReached => {
            add_profile_projects_error_message(locale, error)
        }
        _ => td_string!(locale, errors.api.create_project.unexpected).to_owned(),
    }
}

/// Presents a managed-project update RPC error in `locale`.
#[must_use]
pub fn update_project_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::ProjectNotFound => project_not_found_message(
            error,
            |project_id| {
                td_string!(
                    locale,
                    errors.api.update_project.not_found,
                    project_id = project_id
                )
            },
            || td_string!(locale, errors.api.update_project.unexpected).to_owned(),
        ),
        ErrorReason::ProjectMetadataConflict => {
            td_string!(locale, errors.api.update_project.conflict).to_owned()
        }
        ErrorReason::ProjectUpdateWarningsUnacknowledged => {
            td_string!(locale, errors.api.update_project.warnings_unacknowledged).to_owned()
        }
        _ => td_string!(locale, errors.api.update_project.unexpected).to_owned(),
    }
}

/// Presents a managed-project deletion RPC error in `locale`.
#[must_use]
pub fn delete_project_error_message(locale: Locale, error: &ErrorDetail) -> String {
    project_not_found_or_unexpected(
        error,
        |project_id| {
            td_string!(
                locale,
                errors.api.delete_project.not_found,
                project_id = project_id
            )
        },
        || td_string!(locale, errors.api.delete_project.unexpected).to_owned(),
    )
}

/// Presents a managed-project pause RPC error in `locale`.
#[must_use]
pub fn pause_project_error_message(locale: Locale, error: &ErrorDetail) -> String {
    if error_reason(error) == ErrorReason::ProjectAlreadyPaused {
        return td_string!(locale, errors.api.pause_project.already_paused).to_owned();
    }
    project_not_found_or_unexpected(
        error,
        |project_id| {
            td_string!(
                locale,
                errors.api.pause_project.not_found,
                project_id = project_id
            )
        },
        || td_string!(locale, errors.api.pause_project.unexpected).to_owned(),
    )
}

/// Presents a managed-project resume RPC error in `locale`.
#[must_use]
pub fn resume_project_error_message(locale: Locale, error: &ErrorDetail) -> String {
    if error_reason(error) == ErrorReason::ProjectAlreadyActive {
        return td_string!(locale, errors.api.resume_project.already_active).to_owned();
    }
    project_not_found_or_unexpected(
        error,
        |project_id| {
            td_string!(
                locale,
                errors.api.resume_project.not_found,
                project_id = project_id
            )
        },
        || td_string!(locale, errors.api.resume_project.unexpected).to_owned(),
    )
}

fn project_not_found_or_unexpected(
    error: &ErrorDetail,
    not_found: impl FnOnce(&str) -> String,
    unexpected: impl FnOnce() -> String,
) -> String {
    if error_reason(error) == ErrorReason::ProjectNotFound {
        return project_not_found_message(error, not_found, unexpected);
    }
    unexpected()
}

fn project_not_found_message(
    error: &ErrorDetail,
    not_found: impl FnOnce(&str) -> String,
    unexpected: impl FnOnce() -> String,
) -> String {
    error
        .project_id
        .as_deref()
        .map_or_else(unexpected, not_found)
}

/// Presents a profile-project append RPC error in `locale`.
#[must_use]
pub fn add_profile_projects_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::ProfileNotFound => {
            td_string!(locale, errors.api.add_profile_projects.profile_not_found).to_owned()
        }
        ErrorReason::ProfileProjectLimitReached => {
            td_string!(locale, errors.api.add_profile_projects.limit_reached).to_owned()
        }
        ErrorReason::ProfileTerminalCapacityReached => td_string!(
            locale,
            errors.api.add_profile_projects.terminal_tab_limit_reached
        )
        .to_owned(),
        _ => td_string!(locale, errors.api.add_profile_projects.unexpected).to_owned(),
    }
}

/// Presents a profile update RPC error in `locale`.
#[must_use]
pub fn update_profile_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::ProfileNotFound => {
            td_string!(locale, errors.api.update_profile.profile_not_found).to_owned()
        }
        ErrorReason::ProjectNotFound => error.project_id.as_deref().map_or_else(
            || td_string!(locale, errors.api.update_profile.unexpected).to_owned(),
            |project_id| {
                td_string!(
                    locale,
                    errors.api.update_profile.project_not_found,
                    project_id = project_id
                )
            },
        ),
        ErrorReason::ProjectOrderConflict => {
            td_string!(locale, errors.api.update_profile.conflict).to_owned()
        }
        ErrorReason::ProfileProjectLimitReached => {
            td_string!(locale, errors.api.update_profile.limit_reached).to_owned()
        }
        ErrorReason::ProfileTerminalCapacityReached => {
            td_string!(locale, errors.api.update_profile.terminal_tab_limit_reached).to_owned()
        }
        _ => td_string!(locale, errors.api.update_profile.unexpected).to_owned(),
    }
}

/// Presents a profile-rename RPC error in `locale`.
#[must_use]
pub fn rename_profile_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::ProfileNotFound => {
            td_string!(locale, errors.api.rename_profile.profile_not_found).to_owned()
        }
        ErrorReason::ProfileAlreadyExists if error.profile_name.is_some() => {
            create_profile_error_message(locale, error)
        }
        ErrorReason::ProfileNameConflict => {
            td_string!(locale, errors.api.rename_profile.conflict).to_owned()
        }
        _ => td_string!(locale, errors.api.rename_profile.unexpected).to_owned(),
    }
}

/// Presents a profile-deletion RPC error in `locale`.
#[must_use]
pub fn delete_profile_error_message(locale: Locale, error: &ErrorDetail) -> String {
    if error_reason(error) == ErrorReason::ProfileNotFound {
        return td_string!(locale, errors.api.delete_profile.profile_not_found).to_owned();
    }
    td_string!(locale, errors.api.delete_profile.unexpected).to_owned()
}

/// Presents a profile-project deletion RPC error in `locale`.
#[must_use]
pub fn delete_profile_project_error_message(locale: Locale, error: &ErrorDetail) -> String {
    if error_reason(error) == ErrorReason::ProfileProjectNotFound
        && let Some(project_id) = error.project_id.as_deref()
    {
        return td_string!(
            locale,
            errors.api.delete_profile_project.project_not_found,
            project_id = project_id
        );
    }
    td_string!(locale, errors.api.delete_profile_project.unexpected).to_owned()
}

/// Presents a profile-project move RPC error in `locale`.
#[must_use]
pub fn move_profile_project_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::ProfileProjectNotFound => {
            let Some(project_id) = error.project_id.as_deref() else {
                return td_string!(locale, errors.api.move_profile_project.unexpected).to_owned();
            };
            td_string!(
                locale,
                errors.api.move_profile_project.project_not_found,
                project_id = project_id
            )
        }
        ErrorReason::ProjectOrderConflict => {
            td_string!(locale, errors.api.move_profile_project.conflict).to_owned()
        }
        _ => td_string!(locale, errors.api.move_profile_project.unexpected).to_owned(),
    }
}

/// Presents an active-profile update RPC error in `locale`.
#[must_use]
pub fn set_active_profile_error_message(locale: Locale, error: &ErrorDetail) -> String {
    if error_reason(error) == ErrorReason::ProfileNotFound {
        return td_string!(locale, errors.api.set_active_profile.profile_not_found).to_owned();
    }
    td_string!(locale, errors.api.set_active_profile.unexpected).to_owned()
}

/// Presents a profile file-filter update RPC error in `locale`.
#[must_use]
pub fn set_profile_file_filter_error_message(locale: Locale, error: &ErrorDetail) -> String {
    if error_reason(error) == ErrorReason::ProfileNotFound {
        return td_string!(locale, errors.api.set_profile_file_filter.profile_not_found).to_owned();
    }
    td_string!(locale, errors.api.set_profile_file_filter.unexpected).to_owned()
}

#[must_use]
pub fn update_profile_appearance_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::ProfileAppearanceInUse if error.profile_name.is_some() => {
            td_string!(
                locale,
                profile_appearance.in_use,
                profile_name = error.profile_name.as_deref().unwrap_or_default()
            )
        }
        ErrorReason::ProfileAppearanceConflict => {
            td_string!(locale, profile_appearance.conflict).to_owned()
        }
        ErrorReason::ProfileNotFound => {
            td_string!(locale, errors.api.set_profile_file_filter.profile_not_found).to_owned()
        }
        _ => td_string!(locale, profile_appearance.unexpected).to_owned(),
    }
}

/// Presents a project appearance update RPC error in `locale`.
#[must_use]
pub fn set_project_appearance_error_message(locale: Locale, error: &ErrorDetail) -> String {
    if error_reason(error) == ErrorReason::ProjectNotFound
        && let Some(project_id) = error.project_id.as_deref()
    {
        return td_string!(
            locale,
            errors.api.set_project_appearance.project_not_found,
            project_id = project_id
        );
    }
    td_string!(locale, errors.api.set_project_appearance.unexpected).to_owned()
}

/// Presents a shared terminal action listing error in `locale`.
#[must_use]
pub fn list_terminal_actions_error_message(locale: Locale, _: &ErrorDetail) -> String {
    td_string!(locale, errors.api.list_terminal_actions.unexpected).to_owned()
}

/// Presents a shared terminal action creation error in `locale`.
#[must_use]
pub fn create_terminal_action_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::TerminalActionInvalidDefinition => {
            td_string!(locale, errors.api.create_terminal_action.invalid_definition).to_owned()
        }
        ErrorReason::TerminalActionAlreadyExists => error.label.as_deref().map_or_else(
            || td_string!(locale, errors.api.create_terminal_action.unexpected).to_owned(),
            |label| {
                td_string!(
                    locale,
                    errors.api.create_terminal_action.already_exists,
                    label = label
                )
            },
        ),
        ErrorReason::TerminalActionLimitReached => {
            td_string!(locale, errors.api.create_terminal_action.limit_reached).to_owned()
        }
        _ => td_string!(locale, errors.api.create_terminal_action.unexpected).to_owned(),
    }
}

/// Presents a shared terminal action update error in `locale`.
#[must_use]
pub fn update_terminal_action_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::TerminalActionConflict => {
            td_string!(locale, errors.api.update_terminal_action.conflict).to_owned()
        }
        ErrorReason::TerminalActionNotFound => {
            td_string!(locale, errors.api.update_terminal_action.not_found).to_owned()
        }
        ErrorReason::TerminalActionInvalidDefinition => {
            td_string!(locale, errors.api.update_terminal_action.invalid_definition).to_owned()
        }
        ErrorReason::TerminalActionAlreadyExists => error.label.as_deref().map_or_else(
            || td_string!(locale, errors.api.update_terminal_action.unexpected).to_owned(),
            |label| {
                td_string!(
                    locale,
                    errors.api.update_terminal_action.already_exists,
                    label = label
                )
            },
        ),
        _ => td_string!(locale, errors.api.update_terminal_action.unexpected).to_owned(),
    }
}

/// Presents a shared terminal action deletion error in `locale`.
#[must_use]
pub fn delete_terminal_action_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::TerminalActionNotFound => {
            td_string!(locale, errors.api.delete_terminal_action.not_found).to_owned()
        }
        ErrorReason::TerminalActionInUse => {
            td_string!(locale, errors.api.delete_terminal_action.in_use).to_owned()
        }
        _ => td_string!(locale, errors.api.delete_terminal_action.unexpected).to_owned(),
    }
}

/// Presents a shared action placement loading error in `locale`.
#[must_use]
pub fn get_terminal_action_placements_error_message(locale: Locale, error: &ErrorDetail) -> String {
    if error_reason(error) == ErrorReason::TerminalActionNotFound {
        return td_string!(locale, errors.api.get_terminal_action_placements.not_found).to_owned();
    }
    td_string!(locale, errors.api.get_terminal_action_placements.unexpected).to_owned()
}

/// Presents an atomic shared action placement replacement error in `locale`.
#[must_use]
pub fn replace_terminal_action_placements_error_message(
    locale: Locale,
    error: &ErrorDetail,
) -> String {
    match error_reason(error) {
        ErrorReason::TerminalActionNotFound => td_string!(
            locale,
            errors
                .api
                .replace_terminal_action_placements
                .action_not_found
        )
        .to_owned(),
        ErrorReason::CommandPaletteInvalidConfiguration => td_string!(
            locale,
            errors
                .api
                .replace_terminal_action_placements
                .invalid_configuration
        )
        .to_owned(),
        _ => td_string!(
            locale,
            errors.api.replace_terminal_action_placements.unexpected
        )
        .to_owned(),
    }
}

/// Presents a command-palette loading error in `locale`.
#[must_use]
pub fn get_command_palette_menu_graph_error_message(locale: Locale, error: &ErrorDetail) -> String {
    if error_reason(error) == ErrorReason::NotFound {
        return td_string!(
            locale,
            errors.api.get_command_palette_menu_graph.setup_not_found
        )
        .to_owned();
    }
    td_string!(locale, errors.api.get_command_palette_menu_graph.unexpected).to_owned()
}

/// Presents a keybar loading error in `locale`.
#[must_use]
pub fn get_terminal_keybar_error_message(locale: Locale, error: &ErrorDetail) -> String {
    if error_reason(error) == ErrorReason::NotFound {
        return td_string!(locale, errors.api.get_terminal_keybar.setup_not_found).to_owned();
    }
    td_string!(locale, errors.api.get_terminal_keybar.unexpected).to_owned()
}

/// Presents a command-palette replacement error in `locale`.
#[must_use]
pub fn replace_command_palette_menu_graph_error_message(
    locale: Locale,
    error: &ErrorDetail,
) -> String {
    match error_reason(error) {
        ErrorReason::NotFound => td_string!(
            locale,
            errors
                .api
                .replace_command_palette_menu_graph
                .setup_not_found
        )
        .to_owned(),
        ErrorReason::TerminalActionNotFound => error.terminal_action_id.map_or_else(
            || {
                td_string!(
                    locale,
                    errors.api.replace_command_palette_menu_graph.unexpected
                )
                .to_owned()
            },
            |action_id| {
                td_string!(
                    locale,
                    errors
                        .api
                        .replace_command_palette_menu_graph
                        .action_not_found,
                    action_id = action_id
                )
            },
        ),
        ErrorReason::CommandPaletteInvalidConfiguration => td_string!(
            locale,
            errors
                .api
                .replace_command_palette_menu_graph
                .invalid_configuration
        )
        .to_owned(),
        _ => td_string!(
            locale,
            errors.api.replace_command_palette_menu_graph.unexpected
        )
        .to_owned(),
    }
}

/// Presents a keybar replacement error in `locale`.
#[must_use]
pub fn replace_terminal_keybar_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::NotFound => {
            td_string!(locale, errors.api.replace_terminal_keybar.setup_not_found).to_owned()
        }
        ErrorReason::TerminalActionNotFound => error.terminal_action_id.map_or_else(
            || td_string!(locale, errors.api.replace_terminal_keybar.unexpected).to_owned(),
            |action_id| {
                td_string!(
                    locale,
                    errors.api.replace_terminal_keybar.action_not_found,
                    action_id = action_id
                )
            },
        ),
        ErrorReason::CommandPaletteInvalidConfiguration => td_string!(
            locale,
            errors.api.replace_terminal_keybar.invalid_configuration
        )
        .to_owned(),
        _ => td_string!(locale, errors.api.replace_terminal_keybar.unexpected).to_owned(),
    }
}

/// A moment as the reader's device shows it: its clock time, with its date unless it is today.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeviceTime {
    pub date: Option<String>,
    pub time: String,
}

/// Says in `locale` what the serving box can tell about why `unavailable`'s host does not answer,
/// such as "tower has been asleep or off since 20:22", with its times as `device_time` shows them.
#[must_use]
pub fn host_unavailable_state(
    locale: Locale,
    unavailable: &RemoteHostUnavailable,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> String {
    let host = unavailable.host().as_ref();
    match (unavailable.cause(), unavailable.since().map(device_time)) {
        (RemoteHostUnavailableCause::NotAnswering, _) => {
            td_string!(locale, host_states.not_answering, host = host)
        }
        (RemoteHostUnavailableCause::AsleepOrOff, None) => {
            td_string!(locale, host_states.asleep_or_off, host = host)
        }
        (RemoteHostUnavailableCause::AsleepOrOff, Some(DeviceTime { date: None, time })) => {
            td_string!(
                locale,
                host_states.asleep_or_off_since,
                host = host,
                time = time.as_str()
            )
        }
        (
            RemoteHostUnavailableCause::AsleepOrOff,
            Some(DeviceTime {
                date: Some(date),
                time,
            }),
        ) => td_string!(
            locale,
            host_states.asleep_or_off_since_earlier,
            host = host,
            date = date.as_str(),
            time = time.as_str()
        ),
        (RemoteHostUnavailableCause::MimuxNotAnswering, _) => {
            td_string!(locale, host_states.mimux_not_answering, host = host)
        }
        (RemoteHostUnavailableCause::NetworkUnreachable, _) => {
            td_string!(locale, host_states.network_unreachable, host = host)
        }
        (
            cause @ (RemoteHostUnavailableCause::WentToSleep { .. }
            | RemoteHostUnavailableCause::ShutDown { .. }),
            since,
        ) => host_announced_state(locale, host, cause, since.as_ref()).unwrap_or_default(),
    }
}

/// States in `locale`, in a few words for a list, what the serving box last told about why
/// `unavailable`'s host did not answer, such as "tower asleep or off since 20:22".
#[must_use]
pub fn host_unavailable_brief(
    locale: Locale,
    unavailable: &RemoteHostUnavailable,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> String {
    let host = unavailable.host().as_ref();
    match (unavailable.cause(), unavailable.since().map(device_time)) {
        (RemoteHostUnavailableCause::NotAnswering, _) => {
            td_string!(locale, host_states.brief_not_answering, host = host)
        }
        (RemoteHostUnavailableCause::AsleepOrOff, None) => {
            td_string!(locale, host_states.brief_asleep_or_off, host = host)
        }
        (RemoteHostUnavailableCause::AsleepOrOff, Some(DeviceTime { date: None, time })) => {
            td_string!(
                locale,
                host_states.brief_asleep_or_off_since,
                host = host,
                time = time.as_str()
            )
        }
        (
            RemoteHostUnavailableCause::AsleepOrOff,
            Some(DeviceTime {
                date: Some(date),
                time,
            }),
        ) => td_string!(
            locale,
            host_states.brief_asleep_or_off_since_earlier,
            host = host,
            date = date.as_str(),
            time = time.as_str()
        ),
        (RemoteHostUnavailableCause::MimuxNotAnswering, _) => {
            td_string!(locale, host_states.brief_mimux_not_answering, host = host)
        }
        (RemoteHostUnavailableCause::NetworkUnreachable, _) => {
            td_string!(locale, host_states.brief_network_unreachable, host = host)
        }
        (
            cause @ (RemoteHostUnavailableCause::WentToSleep { .. }
            | RemoteHostUnavailableCause::ShutDown { .. }),
            since,
        ) => host_announced_state(locale, host, cause, since.as_ref()).unwrap_or_default(),
    }
}

/// Says in `locale` what `host` announced about going down, dated by `since` as the device shows
/// it, such as "tower went to sleep at 20:22 (idle)"; `None` for a cause the host did not
/// announce.
#[must_use]
pub fn host_announced_state(
    locale: Locale,
    host: &str,
    cause: RemoteHostUnavailableCause,
    since: Option<&DeviceTime>,
) -> Option<String> {
    let (date, time) = match since {
        None => (None, None),
        Some(DeviceTime { date, time }) => (date.as_deref(), Some(time.as_str())),
    };
    match cause {
        RemoteHostUnavailableCause::WentToSleep { reason } => {
            Some(went_to_sleep_state(locale, host, reason, date, time))
        }
        RemoteHostUnavailableCause::ShutDown { kind } => {
            Some(shut_down_state(locale, host, kind, date, time))
        }
        RemoteHostUnavailableCause::NotAnswering
        | RemoteHostUnavailableCause::AsleepOrOff
        | RemoteHostUnavailableCause::MimuxNotAnswering
        | RemoteHostUnavailableCause::NetworkUnreachable => None,
    }
}

/// Says in `locale` what keeps `host` awake, a sentence per hold, such as "tower stays awake
/// while a terminal there is in use, until about 15:02", with its times as `device_time` shows
/// them; none while nothing holds it.
#[must_use]
pub fn host_kept_awake_states(
    locale: Locale,
    host: &str,
    holds: SleepHolds,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> Vec<String> {
    let agents = holds.agents_working.map(|working| {
        td_string!(
            locale,
            host_states.kept_awake_agents,
            host = host,
            count = working.count().get()
        )
    });
    let terminal = holds.terminal_in_use_until.map(|until| {
        match device_time(RemoteHostTime::from_unix_millis(until.as_millisecond())) {
            DeviceTime { date: None, time } => td_string!(
                locale,
                host_states.kept_awake_terminal_until,
                host = host,
                time = time.as_str()
            ),
            DeviceTime {
                date: Some(date),
                time,
            } => td_string!(
                locale,
                host_states.kept_awake_terminal_until_date,
                host = host,
                date = date.as_str(),
                time = time.as_str()
            ),
        }
    });
    agents.into_iter().chain(terminal).collect()
}

fn went_to_sleep_state(
    locale: Locale,
    host: &str,
    reason: RemoteHostSleepReason,
    date: Option<&str>,
    time: Option<&str>,
) -> String {
    use RemoteHostSleepReason::{Idle, LidClosed, Requested, Unknown};
    match (reason, date, time) {
        (Idle, None, None) => td_string!(locale, host_states.went_to_sleep_idle, host = host),
        (Idle, None, Some(time)) => {
            td_string!(
                locale,
                host_states.went_to_sleep_idle_at,
                host = host,
                time = time
            )
        }
        (Idle, Some(date), time) => td_string!(
            locale,
            host_states.went_to_sleep_idle_earlier,
            host = host,
            date = date,
            time = time.unwrap_or_default()
        ),
        (LidClosed, None, None) => {
            td_string!(locale, host_states.went_to_sleep_lid_closed, host = host)
        }
        (LidClosed, None, Some(time)) => td_string!(
            locale,
            host_states.went_to_sleep_lid_closed_at,
            host = host,
            time = time
        ),
        (LidClosed, Some(date), time) => td_string!(
            locale,
            host_states.went_to_sleep_lid_closed_earlier,
            host = host,
            date = date,
            time = time.unwrap_or_default()
        ),
        (Requested | Unknown, None, None) => {
            td_string!(locale, host_states.went_to_sleep, host = host)
        }
        (Requested | Unknown, None, Some(time)) => {
            td_string!(
                locale,
                host_states.went_to_sleep_at,
                host = host,
                time = time
            )
        }
        (Requested | Unknown, Some(date), time) => td_string!(
            locale,
            host_states.went_to_sleep_earlier,
            host = host,
            date = date,
            time = time.unwrap_or_default()
        ),
    }
}

fn shut_down_state(
    locale: Locale,
    host: &str,
    kind: RemoteHostShutdownKind,
    date: Option<&str>,
    time: Option<&str>,
) -> String {
    use RemoteHostShutdownKind::{PowerOff, Reboot, Unknown};
    match (kind, date, time) {
        (PowerOff | Unknown, None, None) => td_string!(locale, host_states.shut_down, host = host),
        (PowerOff | Unknown, None, Some(time)) => {
            td_string!(locale, host_states.shut_down_at, host = host, time = time)
        }
        (PowerOff | Unknown, Some(date), time) => td_string!(
            locale,
            host_states.shut_down_earlier,
            host = host,
            date = date,
            time = time.unwrap_or_default()
        ),
        (Reboot, None, None) => td_string!(locale, host_states.restarting, host = host),
        (Reboot, None, Some(time)) => {
            td_string!(locale, host_states.restarting_at, host = host, time = time)
        }
        (Reboot, Some(date), time) => td_string!(
            locale,
            host_states.restarting_earlier,
            host = host,
            date = date,
            time = time.unwrap_or_default()
        ),
    }
}

/// A sleep's length in `locale`'s short words, such as "14 min" or "7 h 5 min", counting at least a
/// minute.
#[must_use]
pub fn host_sleep_duration(locale: Locale, asleep_for: std::time::Duration) -> String {
    let minutes = (asleep_for.as_secs() / 60).max(1);
    let (hours, minutes) = (minutes / 60, minutes % 60);
    match (hours, minutes) {
        (0, minutes) => td_string!(locale, host_states.duration_minutes, minutes = minutes),
        (hours, 0) => td_string!(locale, host_states.duration_hours, hours = hours),
        (hours, minutes) => td_string!(
            locale,
            host_states.duration_hours_minutes,
            hours = hours,
            minutes = minutes
        ),
    }
}

/// A duration in `locale`'s short words as the connection log shows it, such as "340 ms", "12 s",
/// or "1 h 5 min".
#[must_use]
pub fn client_event_duration(locale: Locale, duration: std::time::Duration) -> String {
    match duration.as_secs() {
        0 => td_string!(
            locale,
            connections.log_duration_milliseconds,
            milliseconds = duration.as_millis()
        ),
        seconds @ 1..60 => td_string!(locale, connections.log_duration_seconds, seconds = seconds),
        _ => host_sleep_duration(locale, duration),
    }
}

/// What a client event says in `locale` as the connection log lists it, such as "Connection lost
/// after 2 min".
#[must_use]
pub fn client_event_text(locale: Locale, kind: &ClientEventKind) -> String {
    let duration = |duration| client_event_duration(locale, duration);
    let previous = |from: &Option<mimux_models::MachineName>| {
        from.as_ref().map_or_else(
            || td_string!(locale, connections.log_previous_computer).to_owned(),
            ToString::to_string,
        )
    };
    match kind {
        ClientEventKind::PageStarted(_) => {
            td_string!(locale, connections.log_event_started).to_owned()
        }
        ClientEventKind::PageHidden => td_string!(locale, connections.log_event_hidden).to_owned(),
        ClientEventKind::PageShown { hidden_for } => td_string!(
            locale,
            connections.log_event_shown,
            duration = duration(*hidden_for)
        ),
        ClientEventKind::SessionOpened {
            bootstrap,
            handshake,
        } => td_string!(
            locale,
            connections.log_event_opened,
            duration = duration(bootstrap.saturating_add(*handshake))
        ),
        ClientEventKind::SessionOpenFailed { stage, after, .. } => {
            open_failed_text(locale, *stage, duration(*after))
        }
        ClientEventKind::SessionClosed { lifetime, close } => {
            let duration = duration(*lifetime);
            match close {
                SessionClose::Lost { .. } => {
                    td_string!(locale, connections.log_event_lost, duration = duration)
                }
                SessionClose::Clean { .. } => {
                    td_string!(locale, connections.log_event_closed, duration = duration)
                }
            }
        }
        ClientEventKind::SessionOpenInterrupted {
            after,
            interruption,
            ..
        } => open_interrupted_text(locale, *interruption, duration(*after)),
        ClientEventKind::SessionUnresponsive { .. } => {
            td_string!(locale, connections.log_event_unresponsive).to_owned()
        }
        ClientEventKind::TerminalOpenFailed { stage, after } => {
            terminal_open_failed_text(locale, *stage, duration(*after))
        }
        ClientEventKind::TerminalFailed { cause } => terminal_failed_text(locale, *cause),
        ClientEventKind::GatewayMoved {
            from,
            cause: GatewayMoveCause::Unreachable,
        } => td_string!(
            locale,
            connections.log_event_moved_unreachable,
            from = previous(from)
        ),
        ClientEventKind::GatewayMoved {
            from,
            cause: GatewayMoveCause::Chosen,
        } => td_string!(
            locale,
            connections.log_event_moved_chosen,
            from = previous(from)
        ),
        ClientEventKind::BoxGoingDown {
            down: RemoteHostPowerDown::Sleep(_),
        } => td_string!(locale, connections.log_event_going_to_sleep).to_owned(),
        ClientEventKind::BoxGoingDown {
            down: RemoteHostPowerDown::Shutdown(_),
        } => td_string!(locale, connections.log_event_shutting_down).to_owned(),
        ClientEventKind::ServiceWorkerFallback { .. } => {
            td_string!(locale, connections.log_event_fallback).to_owned()
        }
        ClientEventKind::Panic { message } => td_string!(
            locale,
            connections.log_event_panic,
            message = message.as_str()
        ),
        ClientEventKind::Logged {
            severity,
            message,
            repeats,
        } => logged_event_text(locale, *severity, message.as_str(), *repeats),
    }
}

fn open_failed_text(locale: Locale, stage: SessionOpenStage, duration: String) -> String {
    match stage {
        SessionOpenStage::Bootstrap => td_string!(
            locale,
            connections.log_event_bootstrap_failed,
            duration = duration
        ),
        SessionOpenStage::Handshake => td_string!(
            locale,
            connections.log_event_handshake_failed,
            duration = duration
        ),
    }
}

fn open_interrupted_text(
    locale: Locale,
    interruption: SessionOpenInterruption,
    duration: String,
) -> String {
    match interruption {
        SessionOpenInterruption::Abandoned => td_string!(
            locale,
            connections.log_event_open_abandoned,
            duration = duration
        ),
        SessionOpenInterruption::PageHidden => td_string!(
            locale,
            connections.log_event_open_left_pending,
            duration = duration
        ),
    }
}

fn terminal_open_failed_text(locale: Locale, stage: TerminalOpenStage, duration: String) -> String {
    match stage {
        TerminalOpenStage::Session => td_string!(
            locale,
            connections.log_event_terminal_no_session,
            duration = duration
        ),
        TerminalOpenStage::Stream => td_string!(
            locale,
            connections.log_event_terminal_no_stream,
            duration = duration
        ),
        TerminalOpenStage::Hello => td_string!(
            locale,
            connections.log_event_terminal_no_answer,
            duration = duration
        ),
    }
}

fn terminal_failed_text(locale: Locale, cause: TerminalFailureCause) -> String {
    match cause {
        TerminalFailureCause::RetriesSpent => {
            td_string!(locale, connections.log_event_terminal_retries_spent).to_owned()
        }
        TerminalFailureCause::ConnectionLost => {
            td_string!(locale, connections.log_event_terminal_lost).to_owned()
        }
        TerminalFailureCause::Rejected => {
            td_string!(locale, connections.log_event_terminal_rejected).to_owned()
        }
    }
}

fn logged_event_text(
    locale: Locale,
    severity: LoggedSeverity,
    message: &str,
    repeats: u32,
) -> String {
    let text = match severity {
        LoggedSeverity::Error => td_string!(locale, connections.log_event_error, message = message),
        LoggedSeverity::Warning => {
            td_string!(locale, connections.log_event_warning, message = message)
        }
    };
    if repeats == 0 {
        text
    } else {
        td_string!(
            locale,
            connections.log_event_repeats,
            text = text,
            count = repeats
        )
    }
}

/// Says in `locale` when a host that announced its sleep woke and how long it slept, such as
/// "Woke at 20:36 after 14 min asleep".
#[must_use]
pub fn host_woke_message(
    locale: Locale,
    woke: &DeviceTime,
    asleep_for: std::time::Duration,
) -> String {
    let duration = host_sleep_duration(locale, asleep_for);
    match woke {
        DeviceTime { date: None, time } => td_string!(
            locale,
            connections.host_woke,
            time = time.as_str(),
            duration = duration.as_str()
        ),
        DeviceTime {
            date: Some(date),
            time,
        } => td_string!(
            locale,
            connections.host_woke_earlier,
            date = date.as_str(),
            time = time.as_str(),
            duration = duration.as_str()
        ),
    }
}

/// States in `locale`, in a few words for a list, when `host` last answered, such as "gus last
/// answered at 21:10".
#[must_use]
pub fn host_last_answered_brief(locale: Locale, host: &str, answered: &DeviceTime) -> String {
    match answered {
        DeviceTime { date: None, time } => td_string!(
            locale,
            host_states.brief_last_answered,
            host = host,
            time = time.as_str()
        ),
        DeviceTime {
            date: Some(date),
            time,
        } => td_string!(
            locale,
            host_states.brief_last_answered_earlier,
            host = host,
            date = date.as_str(),
            time = time.as_str()
        ),
    }
}

/// Says in `locale` when this box last reached a host, as a sentence, or `None` when it never has.
#[must_use]
pub fn host_last_reached_message(
    locale: Locale,
    last_reached: Option<&DeviceTime>,
) -> Option<String> {
    Some(match last_reached? {
        DeviceTime { date: None, time } => {
            td_string!(
                locale,
                terminal_errors.host_last_reached,
                time = time.as_str()
            )
        }
        DeviceTime {
            date: Some(date),
            time,
        } => td_string!(
            locale,
            terminal_errors.host_last_reached_earlier,
            date = date.as_str(),
            time = time.as_str()
        ),
    })
}

/// Whether [`host_unavailable_state`] already dates the outage, so a "Last reached" sentence beside
/// it would repeat a time.
#[must_use]
pub fn host_unavailable_state_dates_outage(unavailable: &RemoteHostUnavailable) -> bool {
    unavailable.cause().is_away() && unavailable.since().is_some()
}

/// Says in `locale` why `unavailable`'s host does not answer and when this box last reached it,
/// leaving the last contact out when the state already dates the outage.
#[must_use]
pub fn host_unavailable_message(
    locale: Locale,
    unavailable: &RemoteHostUnavailable,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> String {
    let state = host_unavailable_state(locale, unavailable, &device_time);
    let dated = host_unavailable_state_dates_outage(unavailable);
    let last_reached = unavailable.last_reached().map(&device_time);
    match host_last_reached_message(locale, last_reached.as_ref()).filter(|_| !dated) {
        Some(last_reached) => format!("{state}. {last_reached}"),
        None => format!("{state}."),
    }
}

/// Says in `locale` what state `unavailable`'s host is in, undated, as a headline above
/// [`host_away_since`], such as "tower is asleep or off" or "tower went to sleep (idle)".
#[must_use]
pub fn host_away_title(locale: Locale, unavailable: &RemoteHostUnavailable) -> String {
    let host = unavailable.host().as_ref();
    match unavailable.cause() {
        RemoteHostUnavailableCause::NotAnswering => {
            td_string!(locale, host_states.not_answering, host = host)
        }
        RemoteHostUnavailableCause::AsleepOrOff => {
            td_string!(locale, host_states.asleep_or_off, host = host)
        }
        RemoteHostUnavailableCause::MimuxNotAnswering => {
            td_string!(locale, host_states.mimux_not_answering, host = host)
        }
        RemoteHostUnavailableCause::NetworkUnreachable => {
            td_string!(locale, host_states.network_unreachable, host = host)
        }
        cause @ (RemoteHostUnavailableCause::WentToSleep { .. }
        | RemoteHostUnavailableCause::ShutDown { .. }) => {
            host_announced_state(locale, host, cause, None).unwrap_or_default()
        }
    }
}

/// Says in `locale` since when an away host has not answered, as the device shows `since`, and how
/// long ago that was, such as "Since 6:18 AM, 15 hours ago.".
#[must_use]
pub fn host_away_since(locale: Locale, since: &DeviceTime, elapsed: std::time::Duration) -> String {
    let elapsed = elapsed_ago(locale, elapsed);
    match since {
        DeviceTime { date: None, time } => td_string!(
            locale,
            host_away.since,
            time = time.as_str(),
            elapsed = elapsed.as_str()
        ),
        DeviceTime {
            date: Some(date),
            time,
        } => td_string!(
            locale,
            host_away.since_earlier,
            date = date.as_str(),
            time = time.as_str(),
            elapsed = elapsed.as_str()
        ),
    }
}

/// Says in `locale` that the screen shows data saved `elapsed` ago, such as "Showing data saved 3
/// hours ago".
#[must_use]
pub fn saved_data_age(locale: Locale, elapsed: std::time::Duration) -> String {
    let elapsed = elapsed_ago(locale, elapsed);
    td_string!(
        locale,
        connections.status_saved_data_age,
        elapsed = elapsed.as_str()
    )
}

/// Says in `locale` when the shown data was saved, as the device shows `saved_at`, and how long
/// ago that was, such as "Saved at 6:18 AM, 3 hours ago.".
#[must_use]
pub fn saved_data_saved_at(
    locale: Locale,
    saved_at: &DeviceTime,
    elapsed: std::time::Duration,
) -> String {
    let elapsed = elapsed_ago(locale, elapsed);
    match saved_at {
        DeviceTime { date: None, time } => td_string!(
            locale,
            connections.status_saved_data_at,
            time = time.as_str(),
            elapsed = elapsed.as_str()
        ),
        DeviceTime {
            date: Some(date),
            time,
        } => td_string!(
            locale,
            connections.status_saved_data_at_earlier,
            date = date.as_str(),
            time = time.as_str(),
            elapsed = elapsed.as_str()
        ),
    }
}

/// How long ago, in `locale`'s words, counting whole minutes below an hour, whole hours below a
/// day, and whole days after that.
fn elapsed_ago(locale: Locale, elapsed: std::time::Duration) -> String {
    const MINUTE_SECONDS: u64 = 60;
    const HOUR_SECONDS: u64 = 60 * MINUTE_SECONDS;
    const DAY_SECONDS: u64 = 24 * HOUR_SECONDS;
    match elapsed.as_secs() {
        seconds if seconds < MINUTE_SECONDS => {
            td_string!(locale, host_away.elapsed_under_minute).to_owned()
        }
        seconds if seconds < HOUR_SECONDS => td_string!(
            locale,
            host_away.elapsed_minutes,
            count = seconds / MINUTE_SECONDS
        ),
        seconds if seconds < DAY_SECONDS => td_string!(
            locale,
            host_away.elapsed_hours,
            count = seconds / HOUR_SECONDS
        ),
        seconds => td_string!(
            locale,
            host_away.elapsed_days,
            count = seconds / DAY_SECONDS
        ),
    }
}

/// Names in `locale` the rail's mark for an away `host` that holds `tab_count` tabs, such as
/// "tower, asleep or off, 3 tabs".
#[must_use]
pub fn host_away_shelf_mark_label(locale: Locale, host: &str, tab_count: usize) -> String {
    td_string!(locale, host_away.shelf_mark, host = host, count = tab_count)
}

/// Names in `locale` the drawer's row for an away `host` that runs `session_count` of the
/// project's sessions, such as "tower asleep or off, 2 sessions".
#[must_use]
pub fn host_away_drawer_row_label(locale: Locale, host: &str, session_count: usize) -> String {
    td_string!(
        locale,
        host_away.drawer_row,
        host = host,
        count = session_count
    )
}

/// Labels in `locale` the action that wakes `host`, such as "Wake tower".
#[must_use]
pub fn host_wake_label(locale: Locale, host: &str) -> String {
    td_string!(locale, host_wake.wake, host = host)
}

/// Says in `locale` how waking `host` goes at `now`, which `sender`, the box asked to send its
/// wake packet, was asked for, such as "Waking tower… usually about 30 s"; a refusal names
/// `waker`, another box that can wake `host`, when there is one.
#[must_use]
pub fn host_wake_progress_message(
    locale: Locale,
    host: &str,
    sender: &str,
    waker: Option<&str>,
    progress: RemoteHostWakeProgress,
    now: RemoteHostTime,
) -> String {
    let minutes = REMOTE_HOST_WAKE_WAIT_MAX.as_secs() / 60;
    match progress {
        RemoteHostWakeProgress::Sending => td_string!(locale, host_wake.sending, host = host),
        RemoteHostWakeProgress::Waiting { .. }
            if progress
                .waited(now)
                .is_some_and(|waited| waited >= REMOTE_HOST_WAKE_DURATION_USUAL) =>
        {
            td_string!(locale, host_wake.waiting_long, host = host, count = minutes)
        }
        RemoteHostWakeProgress::Waiting { .. } => td_string!(
            locale,
            host_wake.waiting,
            host = host,
            seconds = REMOTE_HOST_WAKE_DURATION_USUAL.as_secs()
        ),
        RemoteHostWakeProgress::Answered => td_string!(locale, host_wake.answered, host = host),
        RemoteHostWakeProgress::Refused(refusal) => {
            host_wake_refusal_message(locale, host, sender, waker, refusal)
        }
        RemoteHostWakeProgress::Failed => {
            td_string!(locale, host_wake.failed, host = host, sender = sender)
        }
        RemoteHostWakeProgress::TimedOut => {
            td_string!(locale, host_wake.timed_out, host = host, count = minutes)
        }
    }
}

/// Says in `locale` why `sender` cannot wake `host`, such as "gus isn't on tower's home network,
/// so it can't wake it.", naming `waker`, another box that answers and can, when there is one.
#[must_use]
pub fn host_wake_refusal_message(
    locale: Locale,
    host: &str,
    sender: &str,
    waker: Option<&str>,
    refusal: RemoteHostWakeRefusal,
) -> String {
    match (refusal, waker) {
        (RemoteHostWakeRefusal::OtherNetwork, Some(waker)) => td_string!(
            locale,
            host_wake.other_network_waker,
            host = host,
            sender = sender,
            waker = waker
        ),
        (RemoteHostWakeRefusal::OtherNetwork, None) => td_string!(
            locale,
            host_wake.other_network,
            host = host,
            sender = sender
        ),
        (RemoteHostWakeRefusal::NetworkUnknown, _) => td_string!(
            locale,
            host_wake.network_unknown,
            host = host,
            sender = sender
        ),
        (RemoteHostWakeRefusal::Unconfigured, _) => {
            td_string!(locale, host_wake.unconfigured, host = host, sender = sender)
        }
    }
}

/// Presents a failed creation of `project`'s terminal session in `locale`: saying why the host
/// does not answer, with its times as `device_time` shows them, or which box has no checkout of
/// the project, or asking to try again.
#[must_use]
pub fn create_project_terminal_session_error_message(
    locale: Locale,
    project: &str,
    error: Option<&ErrorDetail>,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> String {
    if let Some(host) = error
        .filter(|error| error_reason(error) == ErrorReason::ProjectCheckoutMissing)
        .and_then(|error| error.host.clone())
        .and_then(|host| mimux_models::RemoteHost::try_new(host).ok())
    {
        return project_checkout_missing_message(locale, project, host.as_ref());
    }
    match error
        .filter(|error| error_reason(error) == ErrorReason::HostUnavailable)
        .and_then(|error| error.host_unavailable.clone())
        .and_then(|unavailable| RemoteHostUnavailable::try_from(unavailable).ok())
    {
        Some(unavailable) => {
            let state = host_unavailable_state(locale, &unavailable, device_time);
            td_string!(
                locale,
                terminal_errors.create_session_host_unavailable,
                state = state.as_str()
            )
        }
        None => td_string!(locale, terminal_errors.create_session_failed).to_owned(),
    }
}

/// Says in `locale` that `host` has no checkout of `project`, so a session of it was not created
/// there, such as "gus has no checkout of acme, so the session wasn't created.".
#[must_use]
pub fn project_checkout_missing_message(locale: Locale, project: &str, host: &str) -> String {
    td_string!(
        locale,
        terminal_errors.create_session_checkout_missing,
        project = project,
        host = host
    )
}

/// Presents a terminal stream rejection in `locale`, with the times it names as `device_time`
/// shows them.
#[must_use]
pub fn terminal_rejection_message(
    locale: Locale,
    error: &TerminalRejection,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> String {
    match error {
        TerminalRejection::SessionNotFound { session_name } => td_string!(
            locale,
            terminal_errors.session_not_found,
            session_name = session_name.as_ref()
        ),
        TerminalRejection::SessionInspectionFailed => {
            td_string!(locale, terminal_errors.session_inspection_failed).to_owned()
        }
        TerminalRejection::OpenFailed => td_string!(locale, terminal_errors.open_failed).to_owned(),
        TerminalRejection::HostUnavailable(unavailable) => {
            host_unavailable_message(locale, unavailable, device_time)
        }
    }
}

/// Presents a directory-listing RPC error in `locale`, with the times a host's state names as
/// `device_time` shows them.
#[must_use]
pub fn list_files_error_message(
    locale: Locale,
    error: &ErrorDetail,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> String {
    if let Some(state) = refused_host_state(locale, error, device_time) {
        return td_string!(
            locale,
            errors.api.list_files.host_unavailable,
            state = state.as_str()
        );
    }
    match error_reason(error) {
        ErrorReason::DirectoryEntryLimit => {
            td_string!(locale, files.directory_entry_limit).to_owned()
        }
        ErrorReason::PathMustBeAbsolute => with_path(
            error,
            |path| {
                td_string!(
                    locale,
                    errors.api.list_files.path_must_be_absolute,
                    path = path
                )
            },
            || td_string!(locale, errors.api.list_files.unexpected).to_owned(),
        ),
        ErrorReason::NotDirectory => with_path(
            error,
            |path| td_string!(locale, errors.api.list_files.not_directory, path = path),
            || td_string!(locale, errors.api.list_files.unexpected).to_owned(),
        ),
        ErrorReason::NotFound => with_path(
            error,
            |path| td_string!(locale, errors.api.list_files.not_found, path = path),
            || td_string!(locale, errors.api.list_files.unexpected).to_owned(),
        ),
        ErrorReason::AccessDenied => with_path(
            error,
            |path| td_string!(locale, errors.api.list_files.access_denied, path = path),
            || td_string!(locale, errors.api.list_files.unexpected).to_owned(),
        ),
        ErrorReason::FilterUnavailable => {
            td_string!(locale, errors.api.list_files.filter_unavailable).to_owned()
        }
        ErrorReason::Busy => td_string!(locale, errors.api.list_files.busy).to_owned(),
        _ => td_string!(locale, errors.api.list_files.unexpected).to_owned(),
    }
}

/// Presents a file-reading RPC error in `locale`, with the times a host's state names as
/// `device_time` shows them.
#[must_use]
pub fn read_file_error_message(
    locale: Locale,
    error: &ErrorDetail,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> String {
    if let Some(state) = refused_host_state(locale, error, device_time) {
        return td_string!(
            locale,
            errors.api.read_file.host_unavailable,
            state = state.as_str()
        );
    }
    match error_reason(error) {
        ErrorReason::InvalidArgument if error.path.is_none() => {
            td_string!(locale, errors.api.read_file.missing_path).to_owned()
        }
        ErrorReason::PathMustBeAbsolute => with_path(
            error,
            |path| {
                td_string!(
                    locale,
                    errors.api.read_file.path_must_be_absolute,
                    path = path
                )
            },
            || td_string!(locale, errors.api.read_file.unexpected).to_owned(),
        ),
        ErrorReason::NotFile => with_path(
            error,
            |path| td_string!(locale, errors.api.read_file.not_file, path = path),
            || td_string!(locale, errors.api.read_file.unexpected).to_owned(),
        ),
        ErrorReason::NotFound => with_path(
            error,
            |path| td_string!(locale, errors.api.read_file.not_found, path = path),
            || td_string!(locale, errors.api.read_file.unexpected).to_owned(),
        ),
        ErrorReason::AccessDenied => with_path(
            error,
            |path| td_string!(locale, errors.api.read_file.access_denied, path = path),
            || td_string!(locale, errors.api.read_file.unexpected).to_owned(),
        ),
        ErrorReason::FileTooLarge => match (error.path.as_deref(), error.size_bytes) {
            (Some(path), Some(size)) => td_string!(
                locale,
                errors.api.read_file.too_large,
                path = path,
                size = size
            ),
            _ => td_string!(locale, errors.api.read_file.unexpected).to_owned(),
        },
        ErrorReason::Busy => td_string!(locale, errors.api.read_file.busy).to_owned(),
        _ => td_string!(locale, errors.api.read_file.unexpected).to_owned(),
    }
}

/// Presents a file-upload RPC error in `locale`, with the times a host's state names as
/// `device_time` shows them.
#[must_use]
pub fn upload_file_error_message(
    locale: Locale,
    error: &ErrorDetail,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> String {
    if let Some(state) = refused_host_state(locale, error, device_time) {
        return td_string!(
            locale,
            errors.api.upload_file.host_unavailable,
            state = state.as_str()
        );
    }
    match error_reason(error) {
        ErrorReason::InvalidArgument if error.path.is_none() => {
            td_string!(locale, errors.api.upload_file.missing_path).to_owned()
        }
        ErrorReason::PathMustBeAbsolute => with_path(
            error,
            |path| {
                td_string!(
                    locale,
                    errors.api.upload_file.path_must_be_absolute,
                    path = path
                )
            },
            || td_string!(locale, errors.api.upload_file.unexpected).to_owned(),
        ),
        ErrorReason::InvalidFileName => match error.file_name.as_deref() {
            Some(file_name) => td_string!(
                locale,
                errors.api.upload_file.invalid_file_name,
                file_name = file_name
            ),
            None => td_string!(locale, errors.api.upload_file.invalid_request).to_owned(),
        },
        ErrorReason::NotDirectory => with_path(
            error,
            |path| td_string!(locale, errors.api.upload_file.not_directory, path = path),
            || td_string!(locale, errors.api.upload_file.unexpected).to_owned(),
        ),
        ErrorReason::NotFound => with_path(
            error,
            |path| td_string!(locale, errors.api.upload_file.not_found, path = path),
            || td_string!(locale, errors.api.upload_file.unexpected).to_owned(),
        ),
        ErrorReason::AccessDenied => with_path(
            error,
            |path| td_string!(locale, errors.api.upload_file.access_denied, path = path),
            || td_string!(locale, errors.api.upload_file.unexpected).to_owned(),
        ),
        ErrorReason::AlreadyExists => with_path(
            error,
            |path| td_string!(locale, errors.api.upload_file.already_exists, path = path),
            || td_string!(locale, errors.api.upload_file.unexpected).to_owned(),
        ),
        ErrorReason::FileTooLarge => match error.max_size_bytes {
            Some(max_size) => td_string!(
                locale,
                errors.api.upload_file.too_large,
                max_size = max_size
            ),
            None => td_string!(locale, errors.api.upload_file.unexpected).to_owned(),
        },
        ErrorReason::UploadDestinationChanged => {
            td_string!(locale, errors.api.upload_file.destination_changed).to_owned()
        }
        ErrorReason::Busy => td_string!(locale, errors.api.upload_file.busy).to_owned(),
        ErrorReason::UploadSessionNotFound => {
            td_string!(locale, errors.api.upload_file.session_not_found).to_owned()
        }
        ErrorReason::UploadSessionsExhausted => {
            td_string!(locale, errors.api.upload_file.sessions_exhausted).to_owned()
        }
        _ => td_string!(locale, errors.api.upload_file.unexpected).to_owned(),
    }
}

/// Presents a failed terminal session deletion in `locale`: saying why the host does not answer,
/// with its times as `device_time` shows them, or that it failed.
#[must_use]
pub fn delete_terminal_session_error_message(
    locale: Locale,
    error: Option<&ErrorDetail>,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> String {
    match error.and_then(|error| refused_host_state(locale, error, device_time)) {
        Some(state) => td_string!(
            locale,
            project_sessions.delete_host_unavailable,
            state = state.as_str()
        ),
        None => td_string!(locale, project_sessions.delete_failed).to_owned(),
    }
}

/// Why the host `error` refuses work on does not answer, with its times as `device_time` shows
/// them; `None` for an error that names no such host.
fn refused_host_state(
    locale: Locale,
    error: &ErrorDetail,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> Option<String> {
    error
        .host_unavailable
        .clone()
        .filter(|_| error_reason(error) == ErrorReason::HostUnavailable)
        .and_then(|unavailable| RemoteHostUnavailable::try_from(unavailable).ok())
        .map(|unavailable| host_unavailable_state(locale, &unavailable, device_time))
}

fn error_reason(error: &ErrorDetail) -> ErrorReason {
    ErrorReason::try_from(error.reason).unwrap_or(ErrorReason::Unspecified)
}

fn with_path(
    error: &ErrorDetail,
    present: impl FnOnce(&str) -> String,
    absent: impl FnOnce() -> String,
) -> String {
    error.path.as_deref().map_or_else(absent, present)
}

/// Presents an RPC error of turning the phone card on or off in `locale`.
#[must_use]
pub fn phone_card_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::PhoneCardUnconfigured => {
            td_string!(locale, errors.api.phone_card.unconfigured).to_owned()
        }
        ErrorReason::Busy => td_string!(locale, errors.api.phone_card.busy).to_owned(),
        _ => td_string!(locale, errors.api.phone_card.unexpected).to_owned(),
    }
}

#[must_use]
pub fn terminal_controls_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::AlreadyExists => {
            td_string!(locale, floating_controls.already_exists).to_owned()
        }
        ErrorReason::InvalidArgument => {
            td_string!(locale, floating_controls.invalid_arrangement).to_owned()
        }
        _ => terminal_setup_error_message(locale, error),
    }
}

#[must_use]
pub fn terminal_control_appearance_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::TerminalControlsConflict => {
            td_string!(locale, floating_controls.opacity_conflict).to_owned()
        }
        ErrorReason::NotFound => td_string!(locale, terminal_layouts.not_found).to_owned(),
        _ => td_string!(locale, floating_controls.opacity_save_failed).to_owned(),
    }
}

#[must_use]
pub fn terminal_setup_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::TerminalControlsConflict => {
            td_string!(locale, floating_controls.conflict).to_owned()
        }
        ErrorReason::NotFound => td_string!(locale, terminal_layouts.not_found).to_owned(),
        ErrorReason::AlreadyExists => {
            td_string!(locale, terminal_layouts.already_exists).to_owned()
        }
        ErrorReason::TerminalSetupInUse => td_string!(locale, terminal_layouts.in_use).to_owned(),
        ErrorReason::TerminalSetupLimitReached => {
            td_string!(locale, terminal_layouts.limit).to_owned()
        }
        ErrorReason::InvalidArgument => td_string!(locale, terminal_layouts.invalid).to_owned(),
        _ => td_string!(locale, terminal_layouts.save_failed).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use leptos_i18n::Locale as _;
    use mimux_models::{RemoteHostUnavailableCause, sleep_hold::SleepHolds};
    use mimux_wire::{
        pb::{ErrorDetail, ErrorReason},
        terminal::TerminalRejection,
    };

    use super::{
        APPLICATION_LANGUAGE_OPTIONS, ApplicationLanguageSelection, DeviceTime, Locale,
        add_profile_projects_error_message, create_profile_error_message,
        create_project_error_message, create_project_terminal_session_error_message,
        create_terminal_action_error_message, delete_profile_error_message,
        delete_profile_project_error_message, delete_project_error_message,
        delete_terminal_session_error_message, get_command_palette_menu_graph_error_message,
        host_announced_state, host_away_drawer_row_label, host_away_shelf_mark_label,
        host_away_since, host_away_title, host_kept_awake_states, host_last_answered_brief,
        host_sleep_duration, host_unavailable_brief, host_unavailable_state, host_woke_message,
        list_files_error_message, list_profiles_error_message, list_projects_error_message,
        move_profile_project_error_message, pause_project_error_message,
        profile_picker_project_count, read_file_error_message, rename_profile_error_message,
        replace_command_palette_menu_graph_error_message, resolve_locale,
        resume_project_error_message, saved_data_age, saved_data_saved_at,
        set_active_profile_error_message, set_profile_file_filter_error_message,
        set_project_appearance_error_message, terminal_rejection_message,
        update_profile_error_message, update_project_error_message,
        update_terminal_action_error_message, upload_file_error_message,
    };

    fn detail(reason: ErrorReason) -> ErrorDetail {
        ErrorDetail {
            reason: reason.into(),
            ..Default::default()
        }
    }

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

    #[test]
    fn endpoint_errors_are_presented_in_the_selected_locale() {
        let duplicate = ErrorDetail {
            profile_name: Some("trabalho".to_owned()),
            ..detail(ErrorReason::ProfileAlreadyExists)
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
            list_profiles_error_message(Locale::en, &detail(ErrorReason::Unexpected)),
            "Profiles could not be loaded. Try again.",
        );
        assert_eq!(
            list_profiles_error_message(Locale::pt_BR, &detail(ErrorReason::Unexpected)),
            "Não foi possível carregar os perfis. Tente novamente.",
        );
    }

    #[test]
    fn command_palette_errors_preserve_action_and_setup_details() {
        let duplicate = ErrorDetail {
            label: Some("Git status".to_owned()),
            ..detail(ErrorReason::TerminalActionAlreadyExists)
        };
        assert_eq!(
            create_terminal_action_error_message(Locale::en, &duplicate),
            "A shared action named \"Git status\" already exists."
        );
        assert_eq!(
            create_terminal_action_error_message(Locale::pt_BR, &duplicate),
            "Já existe uma ação compartilhada chamada \"Git status\"."
        );
        assert_eq!(
            update_terminal_action_error_message(Locale::en, &duplicate),
            "A shared action named \"Git status\" already exists."
        );
        assert_eq!(
            update_terminal_action_error_message(
                Locale::pt_BR,
                &detail(ErrorReason::TerminalActionNotFound)
            ),
            "Esta ação compartilhada não existe mais."
        );

        let missing_setup = detail(ErrorReason::NotFound);
        assert_eq!(
            get_command_palette_menu_graph_error_message(Locale::en, &missing_setup),
            "This setup no longer exists."
        );

        let missing_action = ErrorDetail {
            terminal_action_id: Some(17),
            ..detail(ErrorReason::TerminalActionNotFound)
        };
        assert_eq!(
            replace_command_palette_menu_graph_error_message(Locale::pt_BR, &missing_action),
            "A ação compartilhada 17 não existe mais."
        );
    }

    fn device_time(time: mimux_models::RemoteHostTime) -> DeviceTime {
        DeviceTime {
            date: (time.unix_millis() < 1_000).then(|| "Nov 26".to_owned()),
            time: "20:22".to_owned(),
        }
    }

    #[test]
    fn terminal_rejections_preserve_semantic_details_in_both_locales() {
        let missing_session = TerminalRejection::SessionNotFound {
            session_name: mimux_models::SessionName::try_new("work".to_owned()).unwrap(),
        };
        let message = |locale, rejection: &TerminalRejection| {
            terminal_rejection_message(locale, rejection, device_time)
        };

        assert_eq!(
            message(Locale::en, &missing_session),
            "No multiplexer session exists with name work.",
        );
        assert_eq!(
            message(Locale::pt_BR, &missing_session),
            "Não existe uma sessão do multiplexador com o nome work.",
        );
        assert_eq!(
            message(Locale::en, &TerminalRejection::SessionInspectionFailed),
            "Terminal availability could not be checked.",
        );
        assert_eq!(
            message(Locale::pt_BR, &TerminalRejection::SessionInspectionFailed),
            "Não foi possível verificar a disponibilidade do terminal.",
        );
        assert_eq!(
            message(Locale::en, &TerminalRejection::OpenFailed),
            "The terminal could not be opened.",
        );
        assert_eq!(
            message(Locale::pt_BR, &TerminalRejection::OpenFailed),
            "Não foi possível abrir o terminal.",
        );
    }

    fn unavailable(
        cause: mimux_models::RemoteHostUnavailableCause,
        last_reached: Option<i64>,
        since: Option<i64>,
    ) -> mimux_models::RemoteHostUnavailable {
        let time = mimux_models::RemoteHostTime::from_unix_millis;
        mimux_models::RemoteHostUnavailable::new(
            mimux_models::RemoteHost::try_new("notebook".to_owned()).unwrap(),
            "ssh: connect to host notebook port 22: Connection timed out".to_owned(),
            cause,
            mimux_models::RemoteHostConnection::try_new(
                last_reached.map(time),
                last_reached.map(|_| time(9_000)),
                since.map(time),
            )
            .unwrap(),
        )
    }

    #[test]
    fn a_tab_on_an_unavailable_host_says_why_it_does_not_answer_and_when_it_was_reached() {
        use mimux_models::RemoteHostUnavailableCause;
        for (locale, cause, last_reached, since, expected) in [
            (
                Locale::en,
                RemoteHostUnavailableCause::NotAnswering,
                Some(5_000),
                None,
                "notebook isn't answering. Last reached at 20:22.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::NotAnswering,
                Some(5_000),
                None,
                "notebook não está respondendo. Último contato às 20:22.",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::NotAnswering,
                Some(500),
                None,
                "notebook isn't answering. Last reached Nov 26 at 20:22.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::NotAnswering,
                Some(500),
                None,
                "notebook não está respondendo. Último contato em Nov 26 às 20:22.",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::NotAnswering,
                None,
                None,
                "notebook isn't answering.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::NotAnswering,
                None,
                None,
                "notebook não está respondendo.",
            ),
        ] {
            let rejection =
                TerminalRejection::HostUnavailable(unavailable(cause, last_reached, since));
            assert_eq!(
                terminal_rejection_message(locale, &rejection, device_time),
                expected
            );
        }
    }

    #[test]
    fn a_host_that_announced_going_down_is_worded_with_its_reason_in_both_locales() {
        use mimux_models::{
            RemoteHostSleepReason::{Idle, LidClosed, Requested, Unknown},
            RemoteHostUnavailableCause::WentToSleep,
        };
        for (locale, cause, since, expected) in [
            (
                Locale::en,
                WentToSleep { reason: Idle },
                Some(6_000),
                "notebook went to sleep at 20:22 (idle)",
            ),
            (
                Locale::pt_BR,
                WentToSleep { reason: Idle },
                Some(6_000),
                "notebook entrou em suspensão às 20:22 por inatividade",
            ),
            (
                Locale::en,
                WentToSleep { reason: LidClosed },
                Some(6_000),
                "notebook went to sleep at 20:22 (lid closed)",
            ),
            (
                Locale::pt_BR,
                WentToSleep { reason: LidClosed },
                Some(500),
                "notebook entrou em suspensão em Nov 26 às 20:22 ao fechar a tampa",
            ),
            (
                Locale::en,
                WentToSleep { reason: Requested },
                Some(6_000),
                "notebook went to sleep at 20:22",
            ),
            (
                Locale::pt_BR,
                WentToSleep { reason: Unknown },
                Some(6_000),
                "notebook entrou em suspensão às 20:22",
            ),
            (
                Locale::en,
                WentToSleep { reason: Unknown },
                None,
                "notebook went to sleep",
            ),
        ] {
            let unavailable = unavailable(cause, None, since);
            assert_eq!(
                host_unavailable_state(locale, &unavailable, device_time),
                expected
            );
            assert_eq!(
                host_unavailable_brief(locale, &unavailable, device_time),
                expected,
                "an announcement is short enough for a list"
            );
        }
        let dated = unavailable(WentToSleep { reason: Idle }, Some(5_000), Some(6_000));
        assert_eq!(
            terminal_rejection_message(
                Locale::en,
                &TerminalRejection::HostUnavailable(dated),
                device_time
            ),
            "notebook went to sleep at 20:22 (idle).",
            "the tab leaves out a last contact the announcement already dates"
        );
        assert_eq!(
            host_announced_state(
                Locale::en,
                "notebook",
                RemoteHostUnavailableCause::AsleepOrOff,
                None
            ),
            None
        );
    }

    #[test]
    fn a_host_that_announced_its_shutdown_says_so_in_both_locales() {
        use mimux_models::{
            RemoteHostShutdownKind::{PowerOff, Reboot},
            RemoteHostUnavailableCause::ShutDown,
        };
        for (locale, cause, since, expected) in [
            (
                Locale::en,
                ShutDown { kind: PowerOff },
                Some(6_000),
                "notebook shut down at 20:22",
            ),
            (
                Locale::pt_BR,
                ShutDown { kind: PowerOff },
                Some(6_000),
                "notebook foi desligado às 20:22",
            ),
            (
                Locale::en,
                ShutDown { kind: Reboot },
                Some(500),
                "notebook began restarting Nov 26 at 20:22",
            ),
            (
                Locale::pt_BR,
                ShutDown { kind: Reboot },
                Some(6_000),
                "notebook começou a reiniciar às 20:22",
            ),
        ] {
            assert_eq!(
                host_unavailable_state(locale, &unavailable(cause, None, since), device_time),
                expected
            );
        }
    }

    #[test]
    fn an_away_hosts_title_leaves_the_time_to_its_since_line_in_both_locales() {
        use mimux_models::{
            RemoteHostShutdownKind::PowerOff,
            RemoteHostSleepReason::Idle,
            RemoteHostUnavailableCause::{AsleepOrOff, ShutDown, WentToSleep},
        };
        for (locale, cause, expected) in [
            (Locale::en, AsleepOrOff, "notebook is asleep or off"),
            (
                Locale::pt_BR,
                AsleepOrOff,
                "notebook está em suspensão ou desligado",
            ),
            (
                Locale::en,
                WentToSleep { reason: Idle },
                "notebook went to sleep (idle)",
            ),
            (
                Locale::pt_BR,
                ShutDown { kind: PowerOff },
                "notebook foi desligado",
            ),
        ] {
            assert_eq!(
                host_away_title(locale, &unavailable(cause, None, Some(6_000))),
                expected
            );
        }
    }

    #[test]
    fn an_away_hosts_since_line_says_how_long_ago_in_whole_units_in_both_locales() {
        let today = DeviceTime {
            date: None,
            time: "6:18 AM".to_owned(),
        };
        let earlier = DeviceTime {
            date: Some("Nov 26".to_owned()),
            time: "6:18".to_owned(),
        };
        let seconds = std::time::Duration::from_secs;
        for (locale, since, elapsed, expected) in [
            (
                Locale::en,
                &today,
                seconds(15 * 3_600 + 59 * 60),
                "Since 6:18 AM, 15 hours ago.",
            ),
            (
                Locale::pt_BR,
                &today,
                seconds(15 * 3_600),
                "Desde 6:18 AM, há 15 horas.",
            ),
            (
                Locale::en,
                &today,
                seconds(59),
                "Since 6:18 AM, less than a minute ago.",
            ),
            (
                Locale::pt_BR,
                &today,
                seconds(30),
                "Desde 6:18 AM, há menos de um minuto.",
            ),
            (
                Locale::en,
                &today,
                seconds(60),
                "Since 6:18 AM, 1 minute ago.",
            ),
            (
                Locale::pt_BR,
                &today,
                seconds(59 * 60),
                "Desde 6:18 AM, há 59 minutos.",
            ),
            (
                Locale::en,
                &today,
                seconds(3_600),
                "Since 6:18 AM, 1 hour ago.",
            ),
            (
                Locale::en,
                &earlier,
                seconds(2 * 86_400),
                "Since Nov 26 at 6:18, 2 days ago.",
            ),
            (
                Locale::pt_BR,
                &earlier,
                seconds(86_400),
                "Desde Nov 26 às 6:18, há 1 dia.",
            ),
        ] {
            assert_eq!(host_away_since(locale, since, elapsed), expected);
        }
    }

    #[test]
    fn saved_data_says_when_it_was_saved_and_how_long_ago_in_both_locales() {
        let today = DeviceTime {
            date: None,
            time: "6:18 AM".to_owned(),
        };
        let earlier = DeviceTime {
            date: Some("Nov 26".to_owned()),
            time: "6:18".to_owned(),
        };
        let seconds = std::time::Duration::from_secs;
        assert_eq!(
            saved_data_age(Locale::en, seconds(3 * 3_600)),
            "Showing data saved 3 hours ago"
        );
        assert_eq!(
            saved_data_age(Locale::pt_BR, seconds(30)),
            "Mostrando dados salvos há menos de um minuto"
        );
        for (locale, saved_at, elapsed, expected) in [
            (
                Locale::en,
                &today,
                seconds(3 * 3_600),
                "Saved at 6:18 AM, 3 hours ago.",
            ),
            (
                Locale::pt_BR,
                &today,
                seconds(5 * 60),
                "Salvos às 6:18 AM, há 5 minutos.",
            ),
            (
                Locale::en,
                &earlier,
                seconds(2 * 86_400),
                "Saved Nov 26 at 6:18, 2 days ago.",
            ),
            (
                Locale::pt_BR,
                &earlier,
                seconds(86_400),
                "Salvos em Nov 26 às 6:18, há 1 dia.",
            ),
        ] {
            assert_eq!(saved_data_saved_at(locale, saved_at, elapsed), expected);
        }
    }

    #[test]
    fn an_away_hosts_mark_and_drawer_row_count_in_both_locales() {
        assert_eq!(
            host_away_shelf_mark_label(Locale::en, "tower", 3),
            "tower, asleep or off, 3 tabs"
        );
        assert_eq!(
            host_away_shelf_mark_label(Locale::en, "tower", 1),
            "tower, asleep or off, 1 tab"
        );
        assert_eq!(
            host_away_shelf_mark_label(Locale::pt_BR, "tower", 3),
            "tower, em suspensão ou desligado, 3 abas"
        );
        assert_eq!(
            host_away_shelf_mark_label(Locale::pt_BR, "tower", 1),
            "tower, em suspensão ou desligado, 1 aba"
        );
        assert_eq!(
            host_away_drawer_row_label(Locale::en, "tower", 2),
            "tower asleep or off, 2 sessions"
        );
        assert_eq!(
            host_away_drawer_row_label(Locale::pt_BR, "tower", 1),
            "tower em suspensão ou desligado, 1 sessão"
        );
    }

    #[test]
    fn a_host_that_woke_says_when_and_how_long_it_slept_in_both_locales() {
        let minutes = |minutes| std::time::Duration::from_mins(minutes);
        let today = DeviceTime {
            date: None,
            time: "20:36".to_owned(),
        };
        assert_eq!(
            host_woke_message(Locale::en, &today, minutes(14)),
            "Woke at 20:36 after 14 min asleep"
        );
        assert_eq!(
            host_woke_message(Locale::pt_BR, &today, minutes(14)),
            "Acordou às 20:36 após 14 min em suspensão"
        );
        let earlier = DeviceTime {
            date: Some("Nov 26".to_owned()),
            time: "06:15".to_owned(),
        };
        assert_eq!(
            host_woke_message(Locale::en, &earlier, minutes(7 * 60 + 5)),
            "Woke Nov 26 at 06:15 after 7 h 5 min asleep"
        );
        assert_eq!(
            host_woke_message(Locale::pt_BR, &earlier, minutes(8 * 60)),
            "Acordou em Nov 26 às 06:15 após 8 h em suspensão"
        );
        assert_eq!(
            host_sleep_duration(Locale::en, std::time::Duration::from_secs(20)),
            "1 min",
            "a short sleep counts as a minute"
        );
    }

    #[test]
    fn what_keeps_a_host_awake_is_a_sentence_per_hold_in_both_locales() {
        let holds = SleepHolds {
            agents_working: std::num::NonZeroUsize::new(2)
                .map(mimux_models::agents::AgentsWorking::new),
            terminal_in_use_until: "2026-11-29T15:02:00Z".parse().ok(),
        };
        let today = |_| DeviceTime {
            date: None,
            time: "15:02".to_owned(),
        };
        assert_eq!(
            host_kept_awake_states(Locale::en, "tower", holds, today),
            [
                "tower stays awake while 2 agents work",
                "tower stays awake while a terminal there is in use, until about 15:02"
            ]
        );
        let one_agent = SleepHolds {
            agents_working: std::num::NonZeroUsize::new(1)
                .map(mimux_models::agents::AgentsWorking::new),
            terminal_in_use_until: None,
        };
        assert_eq!(
            host_kept_awake_states(Locale::pt_BR, "tower", one_agent, today),
            ["tower fica acordado enquanto 1 agente trabalha"]
        );
        let tomorrow = |_| DeviceTime {
            date: Some("Nov 30".to_owned()),
            time: "00:20".to_owned(),
        };
        let terminal = SleepHolds {
            agents_working: None,
            ..holds
        };
        assert_eq!(
            host_kept_awake_states(Locale::pt_BR, "tower", terminal, tomorrow),
            [
                "tower fica acordado enquanto um terminal nele está em uso, até cerca de Nov 30 às 00:20"
            ]
        );
        assert_eq!(
            host_kept_awake_states(Locale::en, "tower", SleepHolds::default(), today),
            Vec::<String>::new()
        );
    }

    #[test]
    fn connection_log_lines_say_what_happened_with_their_durations() {
        use std::time::Duration;

        use mimux_models::connections::client_event::{
            ClientEventKind, ClientEventText, GatewayMoveCause, LoggedSeverity, SessionClose,
            TerminalOpenStage,
        };

        use super::{client_event_duration, client_event_text};

        let lost = ClientEventKind::SessionClosed {
            lifetime: Duration::from_secs(125),
            close: SessionClose::Lost {
                message: ClientEventText::cut("Connection lost."),
            },
        };
        assert_eq!(
            client_event_text(Locale::en, &lost),
            "Connection lost after 2 min"
        );
        assert_eq!(
            client_event_text(Locale::pt_BR, &lost),
            "Conexão perdida após 2 min"
        );
        let opened = ClientEventKind::SessionOpened {
            bootstrap: Duration::from_millis(120),
            handshake: Duration::from_millis(80),
        };
        assert_eq!(
            client_event_text(Locale::en, &opened),
            "Connected in 200 ms"
        );
        assert_eq!(
            client_event_text(
                Locale::en,
                &ClientEventKind::GatewayMoved {
                    from: None,
                    cause: GatewayMoveCause::Unreachable,
                }
            ),
            "Left the previous computer, which stopped answering"
        );
        assert_eq!(
            client_event_text(
                Locale::pt_BR,
                &ClientEventKind::Logged {
                    severity: LoggedSeverity::Error,
                    message: ClientEventText::cut("loading sessions failed"),
                    repeats: 3,
                }
            ),
            "Erro: loading sessions failed (mais 3 vezes)"
        );
        assert_eq!(
            client_event_duration(Locale::en, Duration::from_millis(12_400)),
            "12 s"
        );
        let unanswered = ClientEventKind::TerminalOpenFailed {
            stage: TerminalOpenStage::Hello,
            after: Duration::from_millis(2_100),
        };
        assert_eq!(
            client_event_text(Locale::en, &unanswered),
            "A terminal got no answer from the computer (2 s)"
        );
        assert_eq!(
            client_event_text(Locale::pt_BR, &unanswered),
            "Um terminal não teve resposta do computador (2 s)"
        );
    }

    #[test]
    fn a_tab_on_a_host_classified_as_gone_says_why_in_both_locales() {
        use mimux_models::RemoteHostUnavailableCause;
        for (locale, cause, last_reached, since, expected) in [
            (
                Locale::en,
                RemoteHostUnavailableCause::AsleepOrOff,
                Some(5_000),
                Some(6_000),
                "notebook has been asleep or off since 20:22.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::AsleepOrOff,
                Some(5_000),
                Some(6_000),
                "notebook está em suspensão ou desligado desde 20:22.",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::AsleepOrOff,
                None,
                Some(500),
                "notebook has been asleep or off since Nov 26 at 20:22.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::AsleepOrOff,
                None,
                Some(500),
                "notebook está em suspensão ou desligado desde Nov 26 às 20:22.",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::AsleepOrOff,
                None,
                None,
                "notebook is asleep or off.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::AsleepOrOff,
                None,
                None,
                "notebook está em suspensão ou desligado.",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::MimuxNotAnswering,
                Some(5_000),
                Some(5_000),
                "notebook is on, but its Mimux isn't answering. Last reached at 20:22.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::MimuxNotAnswering,
                Some(5_000),
                Some(5_000),
                "notebook está ligado, mas o Mimux dele não responde. Último contato às 20:22.",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::NetworkUnreachable,
                Some(5_000),
                None,
                "notebook can't be reached over the network. Last reached at 20:22.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::NetworkUnreachable,
                Some(5_000),
                None,
                "notebook não pode ser alcançado pela rede. Último contato às 20:22.",
            ),
        ] {
            let rejection =
                TerminalRejection::HostUnavailable(unavailable(cause, last_reached, since));
            assert_eq!(
                terminal_rejection_message(locale, &rejection, device_time),
                expected
            );
        }
    }

    #[test]
    fn a_host_states_why_it_is_gone_in_a_few_words_for_a_list_in_both_locales() {
        use mimux_models::RemoteHostUnavailableCause;
        for (locale, cause, since, expected) in [
            (
                Locale::en,
                RemoteHostUnavailableCause::AsleepOrOff,
                Some(6_000),
                "notebook asleep or off since 20:22",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::AsleepOrOff,
                Some(6_000),
                "notebook em suspensão ou desligado desde 20:22",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::AsleepOrOff,
                Some(500),
                "notebook asleep or off since Nov 26 at 20:22",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::AsleepOrOff,
                None,
                "notebook asleep or off",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::AsleepOrOff,
                None,
                "notebook em suspensão ou desligado",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::NotAnswering,
                None,
                "notebook not answering",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::NotAnswering,
                None,
                "notebook sem resposta",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::MimuxNotAnswering,
                None,
                "notebook on, its Mimux not answering",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::MimuxNotAnswering,
                None,
                "notebook ligado, com o Mimux sem resposta",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::NetworkUnreachable,
                None,
                "notebook unreachable over the network",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::NetworkUnreachable,
                None,
                "notebook sem acesso pela rede",
            ),
        ] {
            assert_eq!(
                host_unavailable_brief(locale, &unavailable(cause, None, since), device_time),
                expected
            );
        }
        let today = DeviceTime {
            date: None,
            time: "21:10".to_owned(),
        };
        let earlier = DeviceTime {
            date: Some("Nov 26".to_owned()),
            time: "21:10".to_owned(),
        };
        assert_eq!(
            host_last_answered_brief(Locale::en, "gus", &today),
            "gus last answered at 21:10"
        );
        assert_eq!(
            host_last_answered_brief(Locale::pt_BR, "gus", &today),
            "gus respondeu pela última vez às 21:10"
        );
        assert_eq!(
            host_last_answered_brief(Locale::en, "gus", &earlier),
            "gus last answered Nov 26 at 21:10"
        );
        assert_eq!(
            host_last_answered_brief(Locale::pt_BR, "gus", &earlier),
            "gus respondeu pela última vez em Nov 26 às 21:10"
        );
    }

    #[test]
    fn a_creation_refused_on_an_unavailable_host_says_why_and_other_failures_ask_to_retry() {
        let refused = |cause: Option<mimux_wire::pb::RemoteHostUnavailableCause>| ErrorDetail {
            host_unavailable: Some(mimux_wire::pb::TerminalHostUnavailable {
                host: "notebook".to_owned(),
                unavailability: cause.map(|cause| mimux_wire::pb::RemoteHostUnavailability {
                    cause: cause.into(),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..detail(ErrorReason::HostUnavailable)
        };
        let message = |locale, detail: Option<&ErrorDetail>| {
            create_project_terminal_session_error_message(locale, "notes", detail, device_time)
        };
        assert_eq!(
            message(Locale::en, Some(&refused(None))),
            "notebook isn't answering, so the session wasn't created."
        );
        assert_eq!(
            message(Locale::pt_BR, Some(&refused(None))),
            "notebook não está respondendo, então a sessão não foi criada."
        );
        let asleep = refused(Some(
            mimux_wire::pb::RemoteHostUnavailableCause::AsleepOrOff,
        ));
        assert_eq!(
            message(Locale::en, Some(&asleep)),
            "notebook is asleep or off, so the session wasn't created."
        );
        assert_eq!(
            message(Locale::pt_BR, Some(&asleep)),
            "notebook está em suspensão ou desligado, então a sessão não foi criada."
        );
        assert_eq!(
            message(Locale::en, Some(&detail(ErrorReason::TerminalUnavailable))),
            "The terminal session could not be created. Try again."
        );
        let invalid_host = ErrorDetail {
            host_unavailable: Some(mimux_wire::pb::TerminalHostUnavailable {
                host: "-oProxyCommand=x".to_owned(),
                ..Default::default()
            }),
            ..detail(ErrorReason::HostUnavailable)
        };
        assert_eq!(
            message(Locale::en, Some(&invalid_host)),
            "The terminal session could not be created. Try again.",
            "a host that does not decode is not named"
        );
        assert_eq!(
            message(Locale::pt_BR, None),
            "Não foi possível criar a sessão do terminal. Tente novamente."
        );
    }

    #[test]
    fn a_creation_refused_on_a_box_without_the_projects_checkout_names_the_box() {
        let refused = |host: &str| ErrorDetail {
            host: Some(host.to_owned()),
            project_id: Some("NTS".to_owned()),
            path: Some("/srv/notes".to_owned()),
            ..detail(ErrorReason::ProjectCheckoutMissing)
        };
        let message = |locale, detail: &ErrorDetail| {
            create_project_terminal_session_error_message(
                locale,
                "notes",
                Some(detail),
                device_time,
            )
        };
        assert_eq!(
            message(Locale::en, &refused("gus")),
            "gus has no checkout of notes, so the session wasn't created."
        );
        assert_eq!(
            message(Locale::pt_BR, &refused("gus")),
            "gus não tem uma cópia local de notes, então a sessão não foi criada."
        );
        assert_eq!(
            message(Locale::en, &refused("-oProxyCommand=x")),
            "The terminal session could not be created. Try again.",
            "a box whose name does not decode is not named"
        );
    }

    #[test]
    fn file_endpoint_errors_preserve_paths_in_both_locales() {
        let not_directory = ErrorDetail {
            path: Some("/srv/work/README.md".to_owned()),
            ..detail(ErrorReason::NotDirectory)
        };
        assert_eq!(
            list_files_error_message(Locale::en, &not_directory, device_time),
            "This path is not a directory: /srv/work/README.md",
        );
        assert_eq!(
            list_files_error_message(Locale::pt_BR, &not_directory, device_time),
            "Este caminho não é um diretório: /srv/work/README.md",
        );

        let too_large = ErrorDetail {
            path: Some("/srv/work/archive.bin".to_owned()),
            size_bytes: Some(104_857_601),
            ..detail(ErrorReason::FileTooLarge)
        };
        assert_eq!(
            read_file_error_message(Locale::en, &too_large, device_time),
            "This file is too large to preview: /srv/work/archive.bin (104857601 bytes)",
        );
        assert_eq!(
            read_file_error_message(Locale::pt_BR, &too_large, device_time),
            "Este arquivo é grande demais para visualizar: /srv/work/archive.bin (104857601 bytes)",
        );

        let already_exists = ErrorDetail {
            path: Some("/srv/work/notes.md".into()),
            ..detail(ErrorReason::AlreadyExists)
        };
        assert_eq!(
            upload_file_error_message(Locale::en, &already_exists, device_time),
            "A file already exists at /srv/work/notes.md.",
        );
        assert_eq!(
            upload_file_error_message(Locale::pt_BR, &already_exists, device_time),
            "Já existe um arquivo em /srv/work/notes.md.",
        );
    }

    #[test]
    fn work_refused_on_a_host_that_does_not_answer_names_the_hosts_state_in_both_locales() {
        let asleep = ErrorDetail {
            host_unavailable: Some(mimux_wire::pb::TerminalHostUnavailable {
                host: "tower".to_owned(),
                unavailability: Some(mimux_wire::pb::RemoteHostUnavailability {
                    cause: mimux_wire::pb::RemoteHostUnavailableCause::AsleepOrOff.into(),
                    ..Default::default()
                }),
                connection: Some(mimux_wire::pb::RemoteHostConnection {
                    unavailable_since_unix_millis: Some(1_764_000_000_000),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..detail(ErrorReason::HostUnavailable)
        };
        let state = "tower has been asleep or off since 20:22";
        assert_eq!(
            list_files_error_message(Locale::en, &asleep, device_time),
            format!("{state}, so the directory wasn't loaded.")
        );
        assert_eq!(
            read_file_error_message(Locale::en, &asleep, device_time),
            format!("{state}, so the file wasn't loaded.")
        );
        assert_eq!(
            upload_file_error_message(Locale::en, &asleep, device_time),
            format!("{state}, so the file wasn't uploaded.")
        );
        assert_eq!(
            delete_terminal_session_error_message(Locale::en, Some(&asleep), device_time),
            format!("{state}, so the session wasn't deleted.")
        );
        let estado = "tower está em suspensão ou desligado desde 20:22";
        assert_eq!(
            list_files_error_message(Locale::pt_BR, &asleep, device_time),
            format!("{estado}, então o diretório não foi carregado.")
        );
        assert_eq!(
            read_file_error_message(Locale::pt_BR, &asleep, device_time),
            format!("{estado}, então o arquivo não foi carregado.")
        );
        assert_eq!(
            upload_file_error_message(Locale::pt_BR, &asleep, device_time),
            format!("{estado}, então o arquivo não foi enviado.")
        );
        assert_eq!(
            delete_terminal_session_error_message(Locale::pt_BR, Some(&asleep), device_time),
            format!("{estado}, então a sessão não foi excluída.")
        );
        assert_eq!(
            delete_terminal_session_error_message(
                Locale::en,
                Some(&detail(ErrorReason::TerminalUnavailable)),
                device_time
            ),
            "Couldn't delete session."
        );
        assert_eq!(
            delete_terminal_session_error_message(Locale::pt_BR, None, device_time),
            "Não foi possível excluir a sessão."
        );
    }

    #[test]
    fn profile_rename_errors_name_the_conflict_in_both_locales() {
        let name_conflict = detail(ErrorReason::ProfileNameConflict);
        assert_eq!(
            rename_profile_error_message(Locale::en, &name_conflict),
            "The profile was renamed elsewhere. Review its name and save again.",
        );
        assert_eq!(
            rename_profile_error_message(Locale::pt_BR, &name_conflict),
            "O perfil foi renomeado em outro lugar. Revise o nome e salve novamente.",
        );
    }

    #[test]
    fn remaining_profile_endpoint_errors_preserve_details_in_both_locales() {
        let profile_missing = ErrorDetail {
            profile_id: Some(23),
            ..detail(ErrorReason::ProfileNotFound)
        };
        assert_eq!(
            add_profile_projects_error_message(Locale::en, &profile_missing),
            "This profile no longer exists.",
        );
        assert_eq!(
            add_profile_projects_error_message(Locale::pt_BR, &profile_missing),
            "Este perfil não existe mais.",
        );
        let project_limit = detail(ErrorReason::ProfileProjectLimitReached);
        assert_eq!(
            add_profile_projects_error_message(Locale::en, &project_limit),
            "A profile can include at most 30 projects.",
        );
        assert_eq!(
            add_profile_projects_error_message(Locale::pt_BR, &project_limit),
            "Um perfil pode incluir no máximo 30 projetos.",
        );
        assert_eq!(
            update_profile_error_message(Locale::en, &project_limit),
            "A profile can include at most 30 projects.",
        );
        assert_eq!(
            update_profile_error_message(Locale::pt_BR, &project_limit),
            "Um perfil pode incluir no máximo 30 projetos.",
        );
        let project_missing = ErrorDetail {
            profile_id: Some(23),
            project_id: Some("MUX".to_owned()),
            ..detail(ErrorReason::ProfileProjectNotFound)
        };
        assert_eq!(
            delete_profile_project_error_message(Locale::en, &project_missing),
            "\"MUX\" is no longer in this profile.",
        );
        assert_eq!(
            delete_profile_project_error_message(Locale::pt_BR, &project_missing),
            "\"MUX\" não está mais neste perfil.",
        );

        let unavailable_project = ErrorDetail {
            profile_id: Some(23),
            project_id: Some("MUX".to_owned()),
            ..detail(ErrorReason::ProjectNotFound)
        };
        assert_eq!(
            update_profile_error_message(Locale::en, &unavailable_project),
            "The project \"MUX\" is unavailable.",
        );
        assert_eq!(
            update_profile_error_message(Locale::pt_BR, &unavailable_project),
            "O projeto \"MUX\" está indisponível.",
        );

        assert_eq!(
            list_projects_error_message(Locale::en, &detail(ErrorReason::ProjectSourceUnavailable)),
            "Projects could not be loaded. Try again.",
        );
        assert_eq!(
            list_projects_error_message(
                Locale::pt_BR,
                &detail(ErrorReason::ProjectSourceUnavailable),
            ),
            "Não foi possível carregar os projetos. Tente novamente.",
        );

        for (english, portuguese) in [
            (
                delete_profile_error_message(Locale::en, &detail(ErrorReason::Unexpected)),
                delete_profile_error_message(Locale::pt_BR, &detail(ErrorReason::Unexpected)),
            ),
            (
                move_profile_project_error_message(Locale::en, &detail(ErrorReason::Unexpected)),
                move_profile_project_error_message(Locale::pt_BR, &detail(ErrorReason::Unexpected)),
            ),
            (
                set_active_profile_error_message(Locale::en, &detail(ErrorReason::Unexpected)),
                set_active_profile_error_message(Locale::pt_BR, &detail(ErrorReason::Unexpected)),
            ),
            (
                set_profile_file_filter_error_message(Locale::en, &detail(ErrorReason::Unexpected)),
                set_profile_file_filter_error_message(
                    Locale::pt_BR,
                    &detail(ErrorReason::Unexpected),
                ),
            ),
            (
                set_project_appearance_error_message(Locale::en, &detail(ErrorReason::Unexpected)),
                set_project_appearance_error_message(
                    Locale::pt_BR,
                    &detail(ErrorReason::Unexpected),
                ),
            ),
        ] {
            assert!(english.ends_with("Try again."), "{english}");
            assert!(portuguese.ends_with("Tente novamente."), "{portuguese}");
        }
    }

    #[test]
    fn profile_terminal_tab_capacity_errors_are_localized() {
        let tab_limit = detail(ErrorReason::ProfileTerminalCapacityReached);
        assert_eq!(
            add_profile_projects_error_message(Locale::en, &tab_limit),
            "Close some terminal tabs before adding these projects (maximum 32 per profile).",
        );
        assert_eq!(
            update_profile_error_message(Locale::pt_BR, &tab_limit),
            "Feche algumas abas de terminal antes de adicionar estes projetos (máximo de 32 por perfil).",
        );
    }

    #[test]
    fn project_management_errors_preserve_semantic_details() {
        let missing = ErrorDetail {
            project_id: Some("MUX".to_owned()),
            ..detail(ErrorReason::ProjectNotFound)
        };
        assert_eq!(
            update_project_error_message(Locale::en, &missing),
            "The project \"MUX\" no longer exists.",
        );
        assert_eq!(
            delete_project_error_message(Locale::pt_BR, &missing),
            "O projeto \"MUX\" não existe mais.",
        );

        let conflict = detail(ErrorReason::ProjectMetadataConflict);
        assert_eq!(
            create_project_error_message(Locale::en, &conflict),
            "Another project already uses this ID or metadata.",
        );
        assert_eq!(
            update_project_error_message(Locale::pt_BR, &conflict),
            "Outro projeto já usa estes metadados.",
        );
        assert_eq!(
            update_project_error_message(
                Locale::en,
                &detail(ErrorReason::ProjectUpdateWarningsUnacknowledged)
            ),
            "Confirm the session warnings before saving.",
        );

        assert_eq!(
            pause_project_error_message(Locale::en, &detail(ErrorReason::ProjectAlreadyPaused),),
            "The project is already paused.",
        );
        assert_eq!(
            resume_project_error_message(Locale::pt_BR, &detail(ErrorReason::ProjectAlreadyActive),),
            "O projeto já está ativo.",
        );
    }

    #[test]
    fn project_count_uses_each_locales_plural_forms() {
        assert_eq!(profile_picker_project_count(Locale::en, 0), "0 projects",);
        assert_eq!(profile_picker_project_count(Locale::en, 1), "1 project",);
        assert_eq!(profile_picker_project_count(Locale::en, 2), "2 projects",);
        assert_eq!(profile_picker_project_count(Locale::pt_BR, 0), "0 projetos",);
        assert_eq!(profile_picker_project_count(Locale::pt_BR, 1), "1 projeto",);
        assert_eq!(profile_picker_project_count(Locale::pt_BR, 2), "2 projetos",);
    }
}
