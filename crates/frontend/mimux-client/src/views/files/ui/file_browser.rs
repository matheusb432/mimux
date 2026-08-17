//! Files directory listing, navigation, and presentation.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, get_profiles_error_message, list_files_error_message, use_i18n};
use mimux_ui_contracts::test_ids;
use mimux_wire::{FileEntryDto, FileEntryKindDto, FileListingDto, ProfileFileFilterRootDto};

use crate::{
    app::application_navigation::use_app_navigation,
    entities::profiles::api::query::{GetProfilesRequestError, use_get_profiles},
    shared::{
        http::client_api_error::{ClientApiError, EndpointApiError, log_request_error},
        ui::{
            button::{Button, ButtonSize, ButtonVariant},
            chevron::Chevron,
            eyebrow::Eyebrow,
            icon_tile::{IconTile, IconTileTone},
            list_item_text::{ListItemText, ListItemTextPresentation},
            list_row::ListRow,
            lucide_icon::LucideIcon,
            notice_panel::NoticePanel,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::files::{
        api::{file_search, get_file_listing},
        files_view_state::FilesViewState,
        ui::{file_size::format_file_size, project_root_mark::ProjectRootMark},
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
enum FilesDirectoryDestination {
    ProfileFilter,
    Directory(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct BreadcrumbEntry {
    label: String,
    destination: FilesDirectoryDestination,
}

impl BreadcrumbEntry {
    fn profile_filter(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            destination: FilesDirectoryDestination::ProfileFilter,
        }
    }

    fn directory(label: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            destination: FilesDirectoryDestination::Directory(path.into()),
        }
    }
}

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
                        (generation, Ok(FileListingDto::ProfileFilter { roots })),
                    ) if generation == listing_generation.get() => {
                        view! { <ProfileFilterRows roots /> }.into_any()
                    }
                    Some(
                        (
                            generation,
                            Ok(FileListingDto::Directory { path, parent, filter_root, entries }),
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
fn ProfileFilterRows(roots: Vec<ProfileFileFilterRootDto>) -> impl IntoView {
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
    filter_root: Option<ProfileFileFilterRootDto>,
    entries: Vec<FileEntryDto>,
) -> impl IntoView {
    let i18n = use_i18n();
    let files_state = expect_context::<FilesViewState>();
    let query = files_state.query();
    let dir = path.clone();
    let entries_for_rows = entries.clone();
    let unix_time_seconds_current = unix_time_seconds();
    let parent_destination = parent_directory_destination(parent, filter_root.as_ref());

    view! {
        <Breadcrumbs path=&path filter_root=filter_root.as_ref() />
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
fn ParentDirectoryRow(destination: FilesDirectoryDestination) -> impl IntoView {
    let i18n = use_i18n();
    let current_directory = expect_context::<FilesViewState>().current_directory();

    view! {
        <ListRow
            test_id=test_ids::FILES_ROW.value()
            data_file_name=".."
            aria_label=t_string!(i18n, files.back_to_parent)
            on_click=Callback::new(move |()| {
                open_files_directory(&destination, current_directory);
            })
        >
            <IconTile tone=IconTileTone::Neutral>
                <LucideIcon icon=icondata::LuFolderUp size=22 />
            </IconTile>
            <ListItemText presentation=ListItemTextPresentation::Truncated>
                <span>".."</span>
                <span>{move || t_string!(i18n, files.back_to_parent)}</span>
            </ListItemText>
            <Chevron />
        </ListRow>
    }
}

#[component]
pub(in crate::views::files) fn Breadcrumbs<'directory>(
    path: &'directory str,
    filter_root: Option<&'directory ProfileFileFilterRootDto>,
) -> impl IntoView + use<> {
    let files_state = expect_context::<FilesViewState>();
    let current_directory = files_state.current_directory();
    let viewing = files_state.viewing();
    let segments = breadcrumb_entries(path, filter_root);
    let current = segments.len().saturating_sub(1);

    view! {
        <div class="flex min-h-11 items-center gap-2 overflow-x-auto whitespace-nowrap border-b border-line font-mono text-xs">
            {segments
                .into_iter()
                .enumerate()
                .map(|(i, entry)| {
                    let active = i == current;
                    let destination = entry.destination;
                    view! {
                        {(i > 0)
                            .then(|| {
                                view! {
                                    <span class="shrink-0 text-faint" aria-hidden="true">
                                        "/"
                                    </span>
                                }
                            })}
                        <BreadcrumbButton
                            active
                            bounded=true
                            on_click=Callback::new(move |()| {
                                viewing.set(None);
                                open_files_directory(&destination, current_directory);
                            })
                        >
                            {entry.label}
                        </BreadcrumbButton>
                    }
                })
                .collect_view()}
        </div>
    }
}

#[component]
fn BreadcrumbButton(
    children: Children,
    on_click: Callback<()>,
    #[prop(optional)] active: bool,
    #[prop(optional)] bounded: bool,
) -> impl IntoView {
    view! {
        <button
            type="button"
            data-testid=test_ids::FILES_BREADCRUMB.value()
            class="min-h-11 shrink-0 rounded border-0 bg-transparent px-0 py-2 cursor-pointer hover:text-text focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
            class=("max-w-[44vw]", bounded)
            class:overflow-hidden=bounded
            class:text-ellipsis=bounded
            class:whitespace-nowrap=bounded
            class:text-accent=active
            class:text-dim=!active
            aria-current=active.then_some("page")
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}

/// Renders a directory entry. Unsupported entry kinds are disabled.
#[component]
fn EntryRow(entry: FileEntryDto, dir: String, now: u64) -> impl IntoView {
    let i18n = use_i18n();
    let locale = i18n.get_locale_untracked();
    let files_state = expect_context::<FilesViewState>();
    let current_directory = files_state.current_directory();
    let viewing = files_state.viewing();
    let full = join_path(&dir, &entry.name);
    let dir_like = entry.kind.is_dir_like();
    let openable = matches!(
        entry.kind,
        FileEntryKindDto::Dir
            | FileEntryKindDto::File
            | FileEntryKindDto::SymlinkDir
            | FileEntryKindDto::SymlinkFile
    );
    let is_link = matches!(
        entry.kind,
        FileEntryKindDto::SymlinkDir | FileEntryKindDto::SymlinkFile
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
    let icon = if dir_like {
        icondata::LuFolder
    } else {
        icondata::LuFile
    };
    let label = entry.name.clone();

    view! {
        <ListRow
            test_id=test_ids::FILES_ROW.value()
            data_file_name=label.clone()
            disabled=!openable
            on_click=Callback::new(move |()| {
                if dir_like {
                    current_directory.set(Some(full.clone()));
                } else if openable {
                    viewing.set(Some(full.clone()));
                }
            })
        >
            <IconTile tone=IconTileTone::Neutral>
                <LucideIcon icon=icon size=22 />
            </IconTile>
            <ListItemText presentation=ListItemTextPresentation::Truncated>
                <span>{label}</span>
                <span>{meta}</span>
            </ListItemText>
            {dir_like.then(|| view! { <Chevron /> })}
        </ListRow>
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
    filter_root: Option<&ProfileFileFilterRootDto>,
) -> Option<FilesDirectoryDestination> {
    parent
        .map(FilesDirectoryDestination::Directory)
        .or_else(|| filter_root.map(|_| FilesDirectoryDestination::ProfileFilter))
}

fn open_files_directory(
    destination: &FilesDirectoryDestination,
    current_directory: RwSignal<Option<String>>,
) {
    match destination {
        FilesDirectoryDestination::ProfileFilter => current_directory.set(None),
        FilesDirectoryDestination::Directory(path) => {
            current_directory.set(Some(path.clone()));
        }
    }
}

fn breadcrumb_entries(
    path: &str,
    filter_root: Option<&ProfileFileFilterRootDto>,
) -> Vec<BreadcrumbEntry> {
    let Some(filter_root) = filter_root else {
        return absolute_breadcrumb_entries(path);
    };

    let mut entries = vec![
        BreadcrumbEntry::profile_filter("files"),
        BreadcrumbEntry::directory(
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
        entries.push(BreadcrumbEntry::directory(segment, full_path.clone()));
    }
    entries
}

fn absolute_breadcrumb_entries(path: &str) -> Vec<BreadcrumbEntry> {
    let mut entries = vec![BreadcrumbEntry::directory("/", "/")];
    let mut full_path = String::new();
    for segment in path.split('/').filter(|segment| !segment.is_empty()) {
        full_path.push('/');
        full_path.push_str(segment);
        entries.push(BreadcrumbEntry::directory(segment, full_path.clone()));
    }
    entries
}

/// Joins a canonical absolute directory and entry name.
fn join_path(dir: &str, name: &str) -> String {
    if dir == "/" {
        format!("/{name}")
    } else {
        format!("{dir}/{name}")
    }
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
fn entry_meta(locale: Locale, entry: &FileEntryDto, now: u64) -> Option<String> {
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
        ClientApiError::InvalidRequest { .. } => {
            td_string!(locale, errors.client.invalid_request).to_owned()
        }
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
                BreadcrumbEntry::directory("/", "/"),
                BreadcrumbEntry::directory("home", "/home"),
                BreadcrumbEntry::directory("u", "/home/u"),
            ]
        );
        assert_eq!(
            breadcrumb_entries("/", None),
            vec![BreadcrumbEntry::directory("/", "/")]
        );
    }

    #[test]
    fn crumbs_stop_at_the_profile_filter_root() {
        let filter_root = ProfileFileFilterRootDto {
            project_name: mimux_models::ProjectName::try_new("work").unwrap(),
            path: "/srv/work".into(),
            project_mux_session_name: ProjectMuxSessionName::try_new("work").unwrap(),
        };

        assert_eq!(
            breadcrumb_entries("/srv/work/src/api", Some(&filter_root)),
            vec![
                BreadcrumbEntry::profile_filter("files"),
                BreadcrumbEntry::directory("work", "/srv/work"),
                BreadcrumbEntry::directory("src", "/srv/work/src"),
                BreadcrumbEntry::directory("api", "/srv/work/src/api"),
            ]
        );
        assert_eq!(
            breadcrumb_entries("/srv/work", Some(&filter_root)),
            vec![
                BreadcrumbEntry::profile_filter("files"),
                BreadcrumbEntry::directory("work", "/srv/work"),
            ]
        );
    }

    #[test]
    fn parent_navigation_returns_to_the_filter_or_parent_directory() {
        let filter_root = ProfileFileFilterRootDto {
            project_name: mimux_models::ProjectName::try_new("work").unwrap(),
            path: "/srv/work".into(),
            project_mux_session_name: ProjectMuxSessionName::try_new("work").unwrap(),
        };

        assert_eq!(
            parent_directory_destination(None, Some(&filter_root)),
            Some(FilesDirectoryDestination::ProfileFilter),
        );
        assert_eq!(
            parent_directory_destination(Some("/srv/work".into()), Some(&filter_root)),
            Some(FilesDirectoryDestination::Directory("/srv/work".into())),
        );
        assert_eq!(parent_directory_destination(None, None), None);
    }

    #[test]
    fn join_path_handles_the_root_dir() {
        assert_eq!(join_path("/", "etc"), "/etc");
        assert_eq!(join_path("/home/u", "notes.md"), "/home/u/notes.md");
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
        let e = FileEntryDto {
            name: "a.txt".into(),
            kind: FileEntryKindDto::File,
            size: Some(532),
            modified: Some(990),
        };
        assert_eq!(
            entry_meta(Locale::en, &e, 1000),
            Some("532 B · now".to_string())
        );
        let d = FileEntryDto {
            name: "dir".into(),
            kind: FileEntryKindDto::Dir,
            size: None,
            modified: None,
        };
        assert_eq!(entry_meta(Locale::en, &d, 1000), None);
    }
}
