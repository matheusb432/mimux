//! Files directory listing, navigation, and presentation.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, get_profiles_error_message, list_files_error_message, use_i18n};
use mimux_ui_contracts::test_ids;

use crate::{
    app::application_navigation::use_app_navigation,
    entities::profiles::api::query::{GetProfilesRequestError, use_get_profiles},
    shared::{
        grpc::{ClientApiError, EndpointApiError, log_request_error},
        ui::{
            button::{Button, ButtonSize, ButtonVariant},
            chevron::Chevron,
            eyebrow::Eyebrow,
            file_system_browser::{
                DirectoryBreadcrumb, DirectoryBreadcrumbs, DirectoryDestination,
                FileSystemEntryRow, FileSystemRowKind, absolute_directory_breadcrumbs,
                join_directory_path,
            },
            list_item_text::{ListItemText, ListItemTextPresentation},
            list_row::ListRow,
            notice_panel::NoticePanel,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::files::{
        api::{
            file_search,
            get_file_listing::{
                self, FileEntry, FileEntryKind, FileListing, ProfileFileFilterRoot,
            },
        },
        files_view_state::FilesViewState,
        ui::{file_size::format_file_size, project_root_mark::ProjectRootMark},
    },
};

#[component]
pub(in crate::views::files) fn FileBrowser() -> impl IntoView {
    let i18n = use_i18n();
    let files_state = expect_context::<FilesViewState>();
    files_state.query().set(String::new());
    let current_directory = files_state.current_directory();
    let listing_generation = files_state.listing_generation();
    let listing = get_file_listing::use_list_directory(move || get_file_listing::GetFileListing {
        path: current_directory.get(),
        generation: listing_generation.get(),
    });
    view! {
        <ScreenBody presentation=ScreenBodyPresentation::Files>
            <Transition fallback=move || {
                view! {
                    <StatusState
                        message=t_string!(i18n, files.loading)
                        variant=StatusStateVariant::Loading
                    />
                }
            }>
                {move || match listing.get() {
                    Some((generation, Err(error))) if generation == listing_generation.get() => {
                        let message = list_files_request_error_message(i18n.get_locale(), &error);
                        let action = Box::new(move || {
                            view! {
                                <Button
                                    variant=ButtonVariant::AccentSubtle
                                    size=ButtonSize::Compact
                                    on_click=Callback::new(move |()| current_directory.set(None))
                                >
                                    {move || t_string!(i18n, files.go_home)}
                                </Button>
                            }
                                .into_any()
                        }) as Children;
                        view! {
                            <StatusState
                                message
                                action=Some(action)
                                variant=StatusStateVariant::Error
                            />
                        }
                            .into_any()
                    }
                    Some(
                        (generation, Ok(FileListing::ProfileFilter { roots })),
                    ) if generation == listing_generation.get() => {
                        view! { <ProfileFilterRows roots /> }.into_any()
                    }
                    Some(
                        (
                            generation,
                            Ok(FileListing::Directory { path, parent, filter_root, entries }),
                        ),
                    ) if generation == listing_generation.get() => {
                        view! {
                            <DirectoryRows
                                path=path
                                parent=parent
                                filter_root=filter_root
                                entries=entries
                            />
                        }
                            .into_any()
                    }
                    _ => ().into_any(),
                }}
            </Transition>
        </ScreenBody>
    }
}

#[component]
fn ProfileFilterRows(roots: Vec<ProfileFileFilterRoot>) -> impl IntoView {
    let i18n = use_i18n();
    let current_directory = expect_context::<FilesViewState>().current_directory();
    if roots.is_empty() {
        let profiles_query = use_get_profiles();
        let app_navigation = use_app_navigation();
        let open_settings_action = move || {
            Box::new(move || {
                view! {
                    <Button
                        variant=ButtonVariant::AccentSubtle
                        size=ButtonSize::Compact
                        on_click=Callback::new(move |()| app_navigation.files.settings())
                    >
                        {move || t_string!(i18n, files.open_settings)}
                    </Button>
                }
                .into_any()
            }) as Children
        };
        view! {
            {move || {
                profiles_query
                    .with(|profiles_result| match profiles_result {
                        None => {
                            view! {
                                <StatusState
                                    message=t_string!(i18n, files.loading)
                                    action=Some(open_settings_action())
                                    variant=StatusStateVariant::Loading
                                />
                            }
                                .into_any()
                        }
                        Some(Err(error)) => {
                            view! {
                                <StatusState
                                    message=get_profiles_request_error_message(
                                        i18n.get_locale(),
                                        error,
                                    )
                                    action=Some(open_settings_action())
                                    variant=StatusStateVariant::Error
                                />
                            }
                                .into_any()
                        }
                        Some(Ok(profiles)) => {
                            let (message, detail) = if profiles.active_profile().is_some() {
                                (
                                    t_string!(i18n, files.no_project_folders).to_owned(),
                                    Some(t_string!(i18n, files.add_projects_in_settings).to_owned()),
                                )
                            } else {
                                (t_string!(i18n, files.no_active_profile).to_owned(), None)
                            };
                            view! {
                                <NoticePanel>
                                    <p>{message}</p>
                                    {detail.map(|detail| view! { <p class="mt-2">{detail}</p> })}
                                    <div class="mt-3">
                                        <Button
                                            variant=ButtonVariant::AccentSubtle
                                            size=ButtonSize::Compact
                                            on_click=Callback::new(move |()| {
                                                app_navigation.files.settings();
                                            })
                                        >
                                            {move || t_string!(i18n, files.open_settings)}
                                        </Button>
                                    </div>
                                </NoticePanel>
                            }
                                .into_any()
                        }
                    })
            }}
        }
        .into_any()
    } else {
        let roots_for_rows = roots.clone();
        view! {
            <Eyebrow>{move || t_string!(i18n, files.project_folders)}</Eyebrow>
            <For
                each=move || roots_for_rows.clone()
                key=|filter_root| filter_root.path.clone()
                let:filter_root
            >
                {
                    let path = filter_root.path.clone();
                    let project = Some(filter_root.project_mux_session_name);
                    let label = filter_root.project_name.to_string();
                    let detail = filter_root.path.clone();
                    let file_name = label.clone();
                    view! {
                        <ListRow
                            test_id=test_ids::FILES_ROW.value()
                            data_file_name=file_name
                            on_click=Callback::new(move |()| {
                                current_directory.set(Some(path.clone()));
                            })
                        >
                            <ProjectRootMark project=project />
                            <ListItemText presentation=ListItemTextPresentation::MonospaceDetail>
                                <span>{label}</span>
                                <span>{detail}</span>
                            </ListItemText>
                            <Chevron />
                        </ListRow>
                    }
                }
            </For>
        }
        .into_any()
    }
}

#[component]
fn DirectoryRows(
    path: String,
    parent: Option<String>,
    filter_root: Option<ProfileFileFilterRoot>,
    entries: Vec<FileEntry>,
) -> impl IntoView {
    let i18n = use_i18n();
    let files_state = expect_context::<FilesViewState>();
    let query = files_state.query();
    let dir = path.clone();
    let entries_for_rows = entries.clone();
    let unix_time_seconds_current = unix_time_seconds();
    let parent_destination = parent_directory_destination(parent, filter_root.as_ref());

    view! {
        <FilesBreadcrumbs path=&path filter_root=filter_root.as_ref() />
        {parent_destination
            .map(|destination| {
                view! { <ParentDirectoryRow destination /> }
            })}
        {entries
            .is_empty()
            .then(|| {
                view! {
                    <StatusState
                        message=t_string!(i18n, files.empty_directory)
                        variant=StatusStateVariant::Empty
                    />
                }
            })}
        <For
            each=move || {
                let query = query.get();
                if query.is_empty() || file_search::is_absolute_query(&query) {
                    entries_for_rows.clone()
                } else {
                    file_search::ranked_entry_indices(&query, &entries_for_rows)
                        .into_iter()
                        .map(|index| entries_for_rows[index].clone())
                        .collect()
                }
            }
            key=|entry| entry.name.clone()
            let:entry
        >
            <EntryRow entry=entry dir=dir.clone() now=unix_time_seconds_current />
        </For>
    }
}

#[component]
fn ParentDirectoryRow(destination: DirectoryDestination) -> impl IntoView {
    let i18n = use_i18n();
    let current_directory = expect_context::<FilesViewState>().current_directory();

    view! {
        <FileSystemEntryRow
            label=".."
            detail=t_string!(i18n, files.back_to_parent).to_owned()
            kind=FileSystemRowKind::ParentDirectory
            test_id=test_ids::FILES_ROW.value()
            aria_label=t_string!(i18n, files.back_to_parent)
            on_click=Callback::new(move |()| {
                open_files_directory(&destination, current_directory);
            })
        />
    }
}

#[component]
pub(in crate::views::files) fn FilesBreadcrumbs<'directory>(
    path: &'directory str,
    filter_root: Option<&'directory ProfileFileFilterRoot>,
) -> impl IntoView + use<> {
    let files_state = expect_context::<FilesViewState>();
    let current_directory = files_state.current_directory();
    let viewing = files_state.viewing();
    let segments = breadcrumb_entries(path, filter_root);

    view! {
        <DirectoryBreadcrumbs
            entries=segments
            test_id=test_ids::FILES_BREADCRUMB.value()
            on_navigate=Callback::new(move |destination| {
                viewing.set(None);
                open_files_directory(&destination, current_directory);
            })
        />
    }
}

/// Renders a directory entry. Unsupported entry kinds are disabled.
#[component]
fn EntryRow(entry: FileEntry, dir: String, now: u64) -> impl IntoView {
    let i18n = use_i18n();
    let locale = i18n.get_locale_untracked();
    let files_state = expect_context::<FilesViewState>();
    let current_directory = files_state.current_directory();
    let viewing = files_state.viewing();
    let full = join_directory_path(&dir, &entry.name);
    let dir_like = entry.kind.is_dir_like();
    let openable = matches!(
        entry.kind,
        FileEntryKind::Directory
            | FileEntryKind::File
            | FileEntryKind::SymlinkDirectory
            | FileEntryKind::SymlinkFile
    );
    let is_link = matches!(
        entry.kind,
        FileEntryKind::SymlinkDirectory | FileEntryKind::SymlinkFile
    );
    let meta = entry_meta(locale, &entry, now).unwrap_or_else(|| {
        if dir_like {
            t_string!(i18n, files.folder).to_owned()
        } else {
            t_string!(i18n, files.file).to_owned()
        }
    });
    let meta = if is_link {
        td_string!(locale, files.link_meta, meta = meta.as_str())
    } else {
        meta
    };
    let kind = if dir_like {
        FileSystemRowKind::Directory
    } else {
        FileSystemRowKind::File
    };
    let label = entry.name.clone();

    view! {
        <FileSystemEntryRow
            label
            detail=meta
            kind
            test_id=test_ids::FILES_ROW.value()
            disabled=!openable
            on_click=Callback::new(move |()| {
                if dir_like {
                    current_directory.set(Some(full.clone()));
                } else if openable {
                    viewing.set(Some(full.clone()));
                }
            })
        />
    }
}

/// Returns Unix time from the browser clock, which is available on the WASM target.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Date::now returns non-negative unix milliseconds; seconds fit u64"
)]
fn unix_time_seconds() -> u64 {
    (js_sys::Date::now() / 1000.0) as u64
}

fn parent_directory_destination(
    parent: Option<String>,
    filter_root: Option<&ProfileFileFilterRoot>,
) -> Option<DirectoryDestination> {
    parent
        .map(DirectoryDestination::Directory)
        .or_else(|| filter_root.map(|_| DirectoryDestination::Collection))
}

fn open_files_directory(
    destination: &DirectoryDestination,
    current_directory: RwSignal<Option<String>>,
) {
    match destination {
        DirectoryDestination::Collection => current_directory.set(None),
        DirectoryDestination::Directory(path) => {
            current_directory.set(Some(path.clone()));
        }
    }
}

fn breadcrumb_entries(
    path: &str,
    filter_root: Option<&ProfileFileFilterRoot>,
) -> Vec<DirectoryBreadcrumb> {
    let Some(filter_root) = filter_root else {
        return absolute_directory_breadcrumbs(path);
    };

    let mut entries = vec![
        DirectoryBreadcrumb::collection("files"),
        DirectoryBreadcrumb::directory(
            filter_root.project_name.to_string(),
            filter_root.path.clone(),
        ),
    ];
    let Some(relative) = path
        .strip_prefix(&filter_root.path)
        .and_then(|relative| relative.strip_prefix('/'))
    else {
        return entries;
    };
    let mut full_path = filter_root.path.clone();
    for segment in relative.split('/').filter(|segment| !segment.is_empty()) {
        full_path.push('/');
        full_path.push_str(segment);
        entries.push(DirectoryBreadcrumb::directory(segment, full_path.clone()));
    }
    entries
}

/// Formats a compact age for listing metadata.
fn age_label(locale: Locale, now: u64, modified: u64) -> String {
    let secs = now.saturating_sub(modified);
    match secs {
        0..=59 => td_string!(locale, files.modified_now).to_owned(),
        60..=3599 => td_string!(locale, files.modified_minutes, count = secs / 60),
        3600..=86_399 => td_string!(locale, files.modified_hours, count = secs / 3600),
        _ => td_string!(locale, files.modified_days, count = secs / 86_400),
    }
}

/// Formats size and modification age for a directory entry.
fn entry_meta(locale: Locale, entry: &FileEntry, now: u64) -> Option<String> {
    let parts: Vec<String> = [
        entry.size.map(format_file_size),
        entry.modified.map(|m| age_label(locale, now, m)),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn list_files_request_error_message(
    locale: Locale,
    error: &get_file_listing::ListFilesRequestError,
) -> String {
    log_request_error("loading a file directory failed", error);
    match error {
        EndpointApiError::Api { error, .. } => list_files_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn get_profiles_request_error_message(locale: Locale, error: &GetProfilesRequestError) -> String {
    log_request_error("loading profiles for the file browser failed", error);
    match error {
        EndpointApiError::Api { error, .. } => get_profiles_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn client_error_message(locale: Locale, error: &ClientApiError) -> String {
    match error {
        ClientApiError::Timeout => td_string!(locale, errors.client.timeout).to_owned(),
        ClientApiError::Transport => td_string!(locale, errors.client.transport).to_owned(),
        ClientApiError::InvalidResponse => {
            td_string!(locale, errors.client.invalid_response).to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::ProjectMuxSessionName;

    use super::*;

    #[test]
    fn crumbs_walk_the_prefixes_from_root() {
        assert_eq!(
            breadcrumb_entries("/home/u", None),
            vec![
                DirectoryBreadcrumb::directory("/", "/"),
                DirectoryBreadcrumb::directory("home", "/home"),
                DirectoryBreadcrumb::directory("u", "/home/u"),
            ]
        );
        assert_eq!(
            breadcrumb_entries("/", None),
            vec![DirectoryBreadcrumb::directory("/", "/")]
        );
    }

    #[test]
    fn crumbs_stop_at_the_profile_filter_root() {
        let filter_root = ProfileFileFilterRoot {
            project_name: mimux_models::ProjectName::try_new("work").unwrap(),
            path: "/srv/work".into(),
            project_mux_session_name: ProjectMuxSessionName::try_new("work").unwrap(),
        };

        assert_eq!(
            breadcrumb_entries("/srv/work/src/api", Some(&filter_root)),
            vec![
                DirectoryBreadcrumb::collection("files"),
                DirectoryBreadcrumb::directory("work", "/srv/work"),
                DirectoryBreadcrumb::directory("src", "/srv/work/src"),
                DirectoryBreadcrumb::directory("api", "/srv/work/src/api"),
            ]
        );
        assert_eq!(
            breadcrumb_entries("/srv/work", Some(&filter_root)),
            vec![
                DirectoryBreadcrumb::collection("files"),
                DirectoryBreadcrumb::directory("work", "/srv/work"),
            ]
        );
    }

    #[test]
    fn parent_navigation_returns_to_the_filter_or_parent_directory() {
        let filter_root = ProfileFileFilterRoot {
            project_name: mimux_models::ProjectName::try_new("work").unwrap(),
            path: "/srv/work".into(),
            project_mux_session_name: ProjectMuxSessionName::try_new("work").unwrap(),
        };

        assert_eq!(
            parent_directory_destination(None, Some(&filter_root)),
            Some(DirectoryDestination::Collection),
        );
        assert_eq!(
            parent_directory_destination(Some("/srv/work".into()), Some(&filter_root)),
            Some(DirectoryDestination::Directory("/srv/work".into())),
        );
        assert_eq!(parent_directory_destination(None, None), None);
    }

    #[test]
    fn age_label_buckets_by_magnitude() {
        assert_eq!(age_label(Locale::en, 1000, 990), "now");
        assert_eq!(age_label(Locale::en, 1000 + 300, 1000), "5m");
        assert_eq!(age_label(Locale::en, 1000 + 7200, 1000), "2h");
        assert_eq!(age_label(Locale::en, 1000 + 172_800, 1000), "2d");
        assert_eq!(age_label(Locale::pt_BR, 1000, 990), "agora");
        assert_eq!(age_label(Locale::pt_BR, 1000 + 300, 1000), "5min");
    }

    #[test]
    fn entry_meta_joins_size_and_age_for_files() {
        let e = FileEntry {
            name: "a.txt".into(),
            kind: FileEntryKind::File,
            size: Some(532),
            modified: Some(990),
        };
        assert_eq!(
            entry_meta(Locale::en, &e, 1000),
            Some("532 B · now".to_string())
        );
        let d = FileEntry {
            name: "dir".into(),
            kind: FileEntryKind::Directory,
            size: None,
            modified: None,
        };
        assert_eq!(entry_meta(Locale::en, &d, 1000), None);
    }
}
