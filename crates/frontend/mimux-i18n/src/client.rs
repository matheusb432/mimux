//! Leptos integration and translated client presentation.

include!(concat!(env!("OUT_DIR"), "/i18n/mod.rs"));

pub use i18n::*;
use leptos::prelude::*;
use leptos_i18n::Locale as _;
use mimux_wire::{
    AddProfileProjectsApiError, CreateProfileApiError, DeleteProfileApiError,
    DeleteProfileProjectApiError, GetProfilesApiError, ListFilesApiError, ListProjectsApiError,
    MoveProfileProjectApiError, ReadFileApiError, SetActiveProfileApiError,
    SetProfileFileFilterApiError, SetProfileProjectAppearanceApiError, UploadFileApiError,
    terminal::TerminalRejection,
};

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

/// Presents a `GET /profiles` API error in `locale`.
#[must_use]
pub fn get_profiles_error_message(locale: Locale, error: &GetProfilesApiError) -> String {
    match error {
        GetProfilesApiError::Unexpected => {
            td_string!(locale, errors.api.get_profiles.unexpected).to_owned()
        }
    }
}

/// Presents a `POST /profiles` API error in `locale`.
#[must_use]
pub fn create_profile_error_message(locale: Locale, error: &CreateProfileApiError) -> String {
    match error {
        CreateProfileApiError::AlreadyExists { profile_name } => td_string!(
            locale,
            errors.api.create_profile.already_exists,
            profile_name = profile_name.as_str()
        ),
        CreateProfileApiError::Unexpected => {
            td_string!(locale, errors.api.create_profile.unexpected).to_owned()
        }
    }
}

/// Presents a `GET /projects` API error in `locale`.
#[must_use]
pub fn list_projects_error_message(locale: Locale, error: &ListProjectsApiError) -> String {
    match error {
        ListProjectsApiError::Unavailable => {
            td_string!(locale, errors.api.list_projects.unavailable).to_owned()
        }
    }
}

/// Presents a `POST /profiles/{profile_name}/projects` API error in `locale`.
#[must_use]
pub fn add_profile_projects_error_message(
    locale: Locale,
    error: &AddProfileProjectsApiError,
) -> String {
    match error {
        AddProfileProjectsApiError::ProfileNotFound { profile_name } => td_string!(
            locale,
            errors.api.add_profile_projects.profile_not_found,
            profile_name = profile_name.as_str()
        ),
        AddProfileProjectsApiError::Unexpected => {
            td_string!(locale, errors.api.add_profile_projects.unexpected).to_owned()
        }
    }
}

/// Presents a `DELETE /profiles/{profile_name}` API error in `locale`.
#[must_use]
pub fn delete_profile_error_message(locale: Locale, error: &DeleteProfileApiError) -> String {
    match error {
        DeleteProfileApiError::ProfileNotFound { profile_name } => td_string!(
            locale,
            errors.api.delete_profile.profile_not_found,
            profile_name = profile_name.as_str()
        ),
        DeleteProfileApiError::Unexpected => {
            td_string!(locale, errors.api.delete_profile.unexpected).to_owned()
        }
    }
}

/// Presents a profile-project deletion API error in `locale`.
#[must_use]
pub fn delete_profile_project_error_message(
    locale: Locale,
    error: &DeleteProfileProjectApiError,
) -> String {
    match error {
        DeleteProfileProjectApiError::ProjectNotFound {
            profile_name,
            project_id,
        } => td_string!(
            locale,
            errors.api.delete_profile_project.project_not_found,
            profile_name = profile_name.as_str(),
            project_id = project_id.as_ref()
        ),
        DeleteProfileProjectApiError::Unexpected => {
            td_string!(locale, errors.api.delete_profile_project.unexpected).to_owned()
        }
    }
}

/// Presents a profile-project move API error in `locale`.
#[must_use]
pub fn move_profile_project_error_message(
    locale: Locale,
    error: &MoveProfileProjectApiError,
) -> String {
    match error {
        MoveProfileProjectApiError::ProjectNotFound {
            profile_name,
            project_id,
        } => td_string!(
            locale,
            errors.api.move_profile_project.project_not_found,
            profile_name = profile_name.as_str(),
            project_id = project_id.as_ref()
        ),
        MoveProfileProjectApiError::Conflict => {
            td_string!(locale, errors.api.move_profile_project.conflict).to_owned()
        }
        MoveProfileProjectApiError::Unexpected => {
            td_string!(locale, errors.api.move_profile_project.unexpected).to_owned()
        }
    }
}

/// Presents an active-profile update API error in `locale`.
#[must_use]
pub fn set_active_profile_error_message(
    locale: Locale,
    error: &SetActiveProfileApiError,
) -> String {
    match error {
        SetActiveProfileApiError::ProfileNotFound { profile_name } => td_string!(
            locale,
            errors.api.set_active_profile.profile_not_found,
            profile_name = profile_name.as_str()
        ),
        SetActiveProfileApiError::Unexpected => {
            td_string!(locale, errors.api.set_active_profile.unexpected).to_owned()
        }
    }
}

/// Presents a profile file-filter update API error in `locale`.
#[must_use]
pub fn set_profile_file_filter_error_message(
    locale: Locale,
    error: &SetProfileFileFilterApiError,
) -> String {
    match error {
        SetProfileFileFilterApiError::ProfileNotFound { profile_name } => td_string!(
            locale,
            errors.api.set_profile_file_filter.profile_not_found,
            profile_name = profile_name.as_str()
        ),
        SetProfileFileFilterApiError::Unexpected => {
            td_string!(locale, errors.api.set_profile_file_filter.unexpected).to_owned()
        }
    }
}

/// Presents a profile-project appearance update API error in `locale`.
#[must_use]
pub fn set_profile_project_appearance_error_message(
    locale: Locale,
    error: &SetProfileProjectAppearanceApiError,
) -> String {
    match error {
        SetProfileProjectAppearanceApiError::ProjectNotFound {
            profile_name,
            project_id,
        } => td_string!(
            locale,
            errors.api.set_profile_project_appearance.project_not_found,
            profile_name = profile_name.as_str(),
            project_id = project_id.as_ref()
        ),
        SetProfileProjectAppearanceApiError::Unexpected => {
            td_string!(locale, errors.api.set_profile_project_appearance.unexpected).to_owned()
        }
    }
}

/// Presents a terminal WebSocket rejection in `locale`.
#[must_use]
pub fn terminal_rejection_message(locale: Locale, error: &TerminalRejection) -> String {
    match error {
        TerminalRejection::SessionNotFound { .. } => {
            td_string!(locale, terminal.missing_session_todo).to_owned()
        }
        TerminalRejection::SessionInspectionFailed => {
            td_string!(locale, terminal_errors.session_inspection_failed).to_owned()
        }
        TerminalRejection::OpenFailed => td_string!(locale, terminal_errors.open_failed).to_owned(),
    }
}

/// Presents a directory-listing API error in `locale`.
#[must_use]
pub fn list_files_error_message(locale: Locale, error: &ListFilesApiError) -> String {
    match error {
        ListFilesApiError::PathMustBeAbsolute { path } => td_string!(
            locale,
            errors.api.list_files.path_must_be_absolute,
            path = path.as_str()
        ),
        ListFilesApiError::NotDirectory { path } => td_string!(
            locale,
            errors.api.list_files.not_directory,
            path = path.as_str()
        ),
        ListFilesApiError::NotFound { path } => {
            td_string!(
                locale,
                errors.api.list_files.not_found,
                path = path.as_str()
            )
        }
        ListFilesApiError::AccessDenied { path } => td_string!(
            locale,
            errors.api.list_files.access_denied,
            path = path.as_str()
        ),
        ListFilesApiError::FilterUnavailable => {
            td_string!(locale, errors.api.list_files.filter_unavailable).to_owned()
        }
        ListFilesApiError::Busy => td_string!(locale, errors.api.list_files.busy).to_owned(),
        ListFilesApiError::Unexpected => {
            td_string!(locale, errors.api.list_files.unexpected).to_owned()
        }
    }
}

/// Presents a file-reading API error in `locale`.
#[must_use]
pub fn read_file_error_message(locale: Locale, error: &ReadFileApiError) -> String {
    match error {
        ReadFileApiError::MissingPath => {
            td_string!(locale, errors.api.read_file.missing_path).to_owned()
        }
        ReadFileApiError::PathMustBeAbsolute { path } => td_string!(
            locale,
            errors.api.read_file.path_must_be_absolute,
            path = path.as_str()
        ),
        ReadFileApiError::NotFile { path } => {
            td_string!(locale, errors.api.read_file.not_file, path = path.as_str())
        }
        ReadFileApiError::NotFound { path } => {
            td_string!(locale, errors.api.read_file.not_found, path = path.as_str())
        }
        ReadFileApiError::AccessDenied { path } => {
            td_string!(
                locale,
                errors.api.read_file.access_denied,
                path = path.as_str()
            )
        }
        ReadFileApiError::TooLarge { path, size } => td_string!(
            locale,
            errors.api.read_file.too_large,
            path = path.as_str(),
            size = *size
        ),
        ReadFileApiError::Busy => td_string!(locale, errors.api.read_file.busy).to_owned(),
        ReadFileApiError::Unexpected => {
            td_string!(locale, errors.api.read_file.unexpected).to_owned()
        }
    }
}

/// Presents a file-upload API error in `locale`.
#[must_use]
pub fn upload_file_error_message(locale: Locale, error: &UploadFileApiError) -> String {
    match error {
        UploadFileApiError::MissingPath => {
            td_string!(locale, errors.api.upload_file.missing_path).to_owned()
        }
        UploadFileApiError::MissingFile
        | UploadFileApiError::MissingFileName
        | UploadFileApiError::InvalidMultipart => {
            td_string!(locale, errors.api.upload_file.invalid_request).to_owned()
        }
        UploadFileApiError::PathMustBeAbsolute { path } => td_string!(
            locale,
            errors.api.upload_file.path_must_be_absolute,
            path = path.as_str()
        ),
        UploadFileApiError::InvalidFileName { file_name } => td_string!(
            locale,
            errors.api.upload_file.invalid_file_name,
            file_name = file_name.as_str()
        ),
        UploadFileApiError::ExtensionNotAllowed { .. } => {
            td_string!(locale, errors.api.upload_file.extension_not_allowed).to_owned()
        }
        UploadFileApiError::NotDirectory { path } => td_string!(
            locale,
            errors.api.upload_file.not_directory,
            path = path.as_str()
        ),
        UploadFileApiError::NotFound { path } => td_string!(
            locale,
            errors.api.upload_file.not_found,
            path = path.as_str()
        ),
        UploadFileApiError::AccessDenied { path } => td_string!(
            locale,
            errors.api.upload_file.access_denied,
            path = path.as_str()
        ),
        UploadFileApiError::AlreadyExists { path } => td_string!(
            locale,
            errors.api.upload_file.already_exists,
            path = path.as_str()
        ),
        UploadFileApiError::TooLarge { max_size } => td_string!(
            locale,
            errors.api.upload_file.too_large,
            max_size = *max_size
        ),
        UploadFileApiError::Busy => td_string!(locale, errors.api.upload_file.busy).to_owned(),
        UploadFileApiError::Unexpected => {
            td_string!(locale, errors.api.upload_file.unexpected).to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use leptos_i18n::td_string;
    use mimux_models::{ProfileName, ProjectId};
    use mimux_wire::{
        AddProfileProjectsApiError, CreateProfileApiError, DeleteProfileApiError,
        DeleteProfileProjectApiError, GetProfilesApiError, ListFilesApiError, ListProjectsApiError,
        MoveProfileProjectApiError, ReadFileApiError, SetActiveProfileApiError,
        SetProfileFileFilterApiError, SetProfileProjectAppearanceApiError, UploadFileApiError,
        terminal::TerminalRejection,
    };

    use super::{
        Locale, add_profile_projects_error_message, create_profile_error_message,
        delete_profile_error_message, delete_profile_project_error_message,
        get_profiles_error_message, list_files_error_message, list_projects_error_message,
        move_profile_project_error_message, profile_overview_project_count,
        read_file_error_message, resolve_locale, set_active_profile_error_message,
        set_profile_file_filter_error_message, set_profile_project_appearance_error_message,
        terminal_rejection_message, upload_file_error_message,
    };

    fn profile_name() -> ProfileName {
        ProfileName::try_new("trabalho").unwrap()
    }

    fn project_id() -> ProjectId {
        ProjectId::try_new("MUX").unwrap()
    }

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
            profile_name: profile_name(),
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
    fn terminal_rejections_preserve_semantic_details_in_both_locales() {
        let missing_session = TerminalRejection::SessionNotFound {
            session_name: mimux_models::SessionName::try_new("work".to_owned()).unwrap(),
        };

        assert_eq!(
            terminal_rejection_message(Locale::en, &missing_session),
            "TODO: enable creation of tmux session",
        );
        assert_eq!(
            terminal_rejection_message(Locale::pt_BR, &missing_session),
            "TODO: enable creation of tmux session",
        );
        assert_eq!(
            terminal_rejection_message(Locale::en, &TerminalRejection::SessionInspectionFailed),
            "Tmux sessions could not be inspected.",
        );
        assert_eq!(
            terminal_rejection_message(Locale::pt_BR, &TerminalRejection::SessionInspectionFailed,),
            "Não foi possível inspecionar as sessões tmux.",
        );
        assert_eq!(
            terminal_rejection_message(Locale::en, &TerminalRejection::OpenFailed),
            "The terminal could not be opened.",
        );
        assert_eq!(
            terminal_rejection_message(Locale::pt_BR, &TerminalRejection::OpenFailed),
            "Não foi possível abrir o terminal.",
        );
    }

    #[test]
    fn file_endpoint_errors_preserve_paths_in_both_locales() {
        let not_directory = ListFilesApiError::NotDirectory {
            path: "/srv/work/README.md".to_owned(),
        };
        assert_eq!(
            list_files_error_message(Locale::en, &not_directory),
            "This path is not a directory: /srv/work/README.md",
        );
        assert_eq!(
            list_files_error_message(Locale::pt_BR, &not_directory),
            "Este caminho não é um diretório: /srv/work/README.md",
        );

        let too_large = ReadFileApiError::TooLarge {
            path: "/srv/work/archive.bin".to_owned(),
            size: 104_857_601,
        };
        assert_eq!(
            read_file_error_message(Locale::en, &too_large),
            "This file is too large to preview: /srv/work/archive.bin (104857601 bytes)",
        );
        assert_eq!(
            read_file_error_message(Locale::pt_BR, &too_large),
            "Este arquivo é grande demais para visualizar: /srv/work/archive.bin (104857601 bytes)",
        );

        let already_exists = UploadFileApiError::AlreadyExists {
            path: "/srv/work/notes.md".into(),
        };
        assert_eq!(
            upload_file_error_message(Locale::en, &already_exists),
            "A file already exists at /srv/work/notes.md.",
        );
        assert_eq!(
            upload_file_error_message(Locale::pt_BR, &already_exists),
            "Já existe um arquivo em /srv/work/notes.md.",
        );
    }

    #[test]
    fn remaining_profile_endpoint_errors_preserve_details_in_both_locales() {
        let profile_missing = AddProfileProjectsApiError::ProfileNotFound {
            profile_name: profile_name(),
        };
        assert_eq!(
            add_profile_projects_error_message(Locale::en, &profile_missing),
            "The profile \"trabalho\" no longer exists.",
        );
        assert_eq!(
            add_profile_projects_error_message(Locale::pt_BR, &profile_missing),
            "O perfil \"trabalho\" não existe mais.",
        );

        let project_missing = DeleteProfileProjectApiError::ProjectNotFound {
            profile_name: profile_name(),
            project_id: project_id(),
        };
        assert_eq!(
            delete_profile_project_error_message(Locale::en, &project_missing),
            "\"MUX\" is no longer in \"trabalho\".",
        );
        assert_eq!(
            delete_profile_project_error_message(Locale::pt_BR, &project_missing),
            "\"MUX\" não está mais em \"trabalho\".",
        );

        assert_eq!(
            list_projects_error_message(Locale::en, &ListProjectsApiError::Unavailable),
            "Tracked projects could not be loaded. Try again.",
        );
        assert_eq!(
            list_projects_error_message(Locale::pt_BR, &ListProjectsApiError::Unavailable),
            "Não foi possível carregar os projetos rastreados. Tente novamente.",
        );

        for (english, portuguese) in [
            (
                delete_profile_error_message(Locale::en, &DeleteProfileApiError::Unexpected),
                delete_profile_error_message(Locale::pt_BR, &DeleteProfileApiError::Unexpected),
            ),
            (
                move_profile_project_error_message(
                    Locale::en,
                    &MoveProfileProjectApiError::Unexpected,
                ),
                move_profile_project_error_message(
                    Locale::pt_BR,
                    &MoveProfileProjectApiError::Unexpected,
                ),
            ),
            (
                set_active_profile_error_message(Locale::en, &SetActiveProfileApiError::Unexpected),
                set_active_profile_error_message(
                    Locale::pt_BR,
                    &SetActiveProfileApiError::Unexpected,
                ),
            ),
            (
                set_profile_file_filter_error_message(
                    Locale::en,
                    &SetProfileFileFilterApiError::Unexpected,
                ),
                set_profile_file_filter_error_message(
                    Locale::pt_BR,
                    &SetProfileFileFilterApiError::Unexpected,
                ),
            ),
            (
                set_profile_project_appearance_error_message(
                    Locale::en,
                    &SetProfileProjectAppearanceApiError::Unexpected,
                ),
                set_profile_project_appearance_error_message(
                    Locale::pt_BR,
                    &SetProfileProjectAppearanceApiError::Unexpected,
                ),
            ),
        ] {
            assert!(english.ends_with("Try again."), "{english}");
            assert!(portuguese.ends_with("Tente novamente."), "{portuguese}");
        }
    }

    #[test]
    fn add_project_copy_uses_locale_plural_rules() {
        assert_eq!(
            td_string!(
                Locale::en,
                add_project.added,
                count = 1,
                profile_name = "work"
            ),
            "Added 1 project to \"work\"",
        );
        assert_eq!(
            td_string!(
                Locale::pt_BR,
                add_project.added,
                count = 2,
                profile_name = "trabalho"
            ),
            "Adicionados 2 projetos a \"trabalho\"",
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
