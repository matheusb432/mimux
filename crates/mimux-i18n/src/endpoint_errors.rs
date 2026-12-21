use mimux_models::{RemoteHostTime, RemoteHostUnavailable};
use mimux_wire::{
    pb::{ErrorDetail, ErrorReason},
    terminal::TerminalRejection,
};

use crate::{
    Locale,
    host_state::{DeviceTime, host_unavailable_message, host_unavailable_state},
    td_string,
};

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
        ErrorReason::ProjectNotFound => project_not_found_message(
            error,
            |project_id| {
                td_string!(
                    locale,
                    errors.api.update_profile.project_not_found,
                    project_id = project_id
                )
            },
            || td_string!(locale, errors.api.update_profile.unexpected).to_owned(),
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
    let unexpected = || td_string!(locale, errors.api.delete_profile_project.unexpected).to_owned();
    match error_reason(error) {
        ErrorReason::ProfileProjectNotFound => project_not_found_message(
            error,
            |project_id| {
                td_string!(
                    locale,
                    errors.api.delete_profile_project.project_not_found,
                    project_id = project_id
                )
            },
            unexpected,
        ),
        _ => unexpected(),
    }
}

/// Presents a profile-project move RPC error in `locale`.
#[must_use]
pub fn move_profile_project_error_message(locale: Locale, error: &ErrorDetail) -> String {
    match error_reason(error) {
        ErrorReason::ProfileProjectNotFound => project_not_found_message(
            error,
            |project_id| {
                td_string!(
                    locale,
                    errors.api.move_profile_project.project_not_found,
                    project_id = project_id
                )
            },
            || td_string!(locale, errors.api.move_profile_project.unexpected).to_owned(),
        ),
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
    project_not_found_or_unexpected(
        error,
        |project_id| {
            td_string!(
                locale,
                errors.api.set_project_appearance.project_not_found,
                project_id = project_id
            )
        },
        || td_string!(locale, errors.api.set_project_appearance.unexpected).to_owned(),
    )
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
        ErrorReason::TerminalActionAlreadyExists => with_label(
            error,
            |label| {
                td_string!(
                    locale,
                    errors.api.create_terminal_action.already_exists,
                    label = label
                )
            },
            || td_string!(locale, errors.api.create_terminal_action.unexpected).to_owned(),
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
        ErrorReason::TerminalActionAlreadyExists => with_label(
            error,
            |label| {
                td_string!(
                    locale,
                    errors.api.update_terminal_action.already_exists,
                    label = label
                )
            },
            || td_string!(locale, errors.api.update_terminal_action.unexpected).to_owned(),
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

fn with_label(
    error: &ErrorDetail,
    present: impl FnOnce(&str) -> String,
    absent: impl FnOnce() -> String,
) -> String {
    error.label.as_deref().map_or_else(absent, present)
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
    use mimux_wire::{
        pb::{ErrorDetail, ErrorReason},
        terminal::TerminalRejection,
    };

    use super::{
        Locale, add_profile_projects_error_message, create_profile_error_message,
        create_project_error_message, create_project_terminal_session_error_message,
        create_terminal_action_error_message, delete_profile_error_message,
        delete_profile_project_error_message, delete_project_error_message,
        delete_terminal_session_error_message, get_command_palette_menu_graph_error_message,
        list_files_error_message, list_profiles_error_message, list_projects_error_message,
        move_profile_project_error_message, pause_project_error_message,
        profile_picker_project_count, read_file_error_message, rename_profile_error_message,
        replace_command_palette_menu_graph_error_message, resume_project_error_message,
        set_active_profile_error_message, set_profile_file_filter_error_message,
        set_project_appearance_error_message, terminal_rejection_message,
        update_profile_error_message, update_project_error_message,
        update_terminal_action_error_message, upload_file_error_message,
    };
    use crate::test_support::device_time;

    fn detail(reason: ErrorReason) -> ErrorDetail {
        ErrorDetail {
            reason: reason.into(),
            ..Default::default()
        }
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
            "The terminal couldn't start. Run mimux doctor on your computer, then try again."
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
            "The terminal couldn't start. Run mimux doctor on your computer, then try again.",
            "a host that does not decode is not named"
        );
        assert_eq!(
            message(Locale::pt_BR, None),
            "Não foi possível iniciar o terminal. Execute mimux doctor no computador e tente de novo."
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
            "The terminal couldn't start. Run mimux doctor on your computer, then try again.",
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
    fn project_not_found_errors_name_the_project_or_ask_to_retry_without_its_id() {
        let missing = |reason: ErrorReason, project_id: Option<&str>| ErrorDetail {
            project_id: project_id.map(str::to_owned),
            ..detail(reason)
        };
        for (message, reason, named, unnamed) in [
            (
                update_profile_error_message as fn(Locale, &ErrorDetail) -> String,
                ErrorReason::ProjectNotFound,
                "The project \"MUX\" is unavailable.",
                "The profile projects could not be saved. Try again.",
            ),
            (
                delete_profile_project_error_message,
                ErrorReason::ProfileProjectNotFound,
                "\"MUX\" is no longer in this profile.",
                "The project could not be removed. Try again.",
            ),
            (
                move_profile_project_error_message,
                ErrorReason::ProfileProjectNotFound,
                "\"MUX\" is no longer in this profile.",
                "The project could not be moved. Try again.",
            ),
            (
                set_project_appearance_error_message,
                ErrorReason::ProjectNotFound,
                "The project \"MUX\" no longer exists.",
                "The project appearance could not be updated. Try again.",
            ),
        ] {
            assert_eq!(message(Locale::en, &missing(reason, Some("MUX"))), named);
            assert_eq!(message(Locale::en, &missing(reason, None)), unnamed);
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
