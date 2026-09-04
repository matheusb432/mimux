//! Files directory listing, navigation, and presentation.

use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, list_files_error_message, list_profiles_error_message, use_i18n};
use mimux_models::FileSearchMatch;
use mimux_ui_contracts::test_ids;

use crate::{
    app::application_navigation::use_app_navigation,
    entities::profiles::api::query::{active_profile_id, use_get_active_profile},
    shared::{
        error::log_error,
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            button::{Button, ButtonSize, ButtonVariant},
            chevron::Chevron,
            eyebrow::Eyebrow,
            file_icon::{FileIcon, FileIconKind},
            file_system_browser::{
                DirectoryBreadcrumb, DirectoryBreadcrumbs, DirectoryDestination,
                FileSystemEntryRow, FileSystemRowKind, absolute_directory_breadcrumbs,
                join_directory_path,
            },
            highlighted_text::HighlightedText,
            icon_tile::{IconTile, IconTileTone},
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
            get_profile_file_scope::{
                ProfileFileRoot, ProfileFileScope, use_active_profile_file_scope,
            },
            list_directory::{self, DirectoryListing, DirectoryTarget, FileEntry, FileEntryKind},
            search_files::{
                self, SearchFileEntry, SearchFilesIncompleteReason, SearchFilesQuery,
                SearchFilesResult, SearchFilesTarget,
            },
        },
        files_view_state::{FileSearchMode, FilesViewState},
        ui::{file_size::format_file_size, project_root_mark::ProjectRootMark},
    },
};

const RECURSIVE_SEARCH_DEBOUNCE_MS: u32 = 300;

#[derive(Clone, Debug, Eq, PartialEq)]
struct CompletedRecursiveSearch {
    query: String,
    result: SearchFilesResult,
}

#[component]
pub(in crate::views::files) fn FileBrowser() -> impl IntoView {
    let files_state = expect_context::<FilesViewState>();
    let current_directory = files_state.current_directory();
    let listing_generation = files_state.listing_generation();
    let active_profile_resource = use_get_active_profile();
    let profile_file_scope =
        use_active_profile_file_scope(active_profile_resource, listing_generation);
    let listing = list_directory::use_list_directory(move || list_directory::ListDirectory {
        target: current_directory.get().unwrap_or(DirectoryTarget::Home),
        generation: listing_generation.get(),
    });
    let recursive_results = use_recursive_search(files_state, active_profile_resource);
    let recursive_pending = files_state.recursive_search_pending();
    let i18n = use_i18n();

    view! {
        <ScreenBody presentation=ScreenBodyPresentation::Files>
            <Transition fallback=move || ()>
                {move || {
                    let recursive_active = recursive_search_is_active(files_state);
                    if recursive_active && let Some(completed) = recursive_results.get() {
                        return view! {
                            <RecursiveSearchRows completed disabled=recursive_pending.get() />
                        }
                            .into_any();
                    }
                    let disabled = recursive_active && recursive_pending.get();
                    let content = match (profile_file_scope.get(), listing.get()) {
                        (Some(Some(Err(error))), _) => {
                            view! {
                                <FileBrowserRequestError
                                    error
                                    context="loading a profile file scope failed"
                                    action_label=t_string!(i18n, common.retry).to_owned()
                                    on_action=Callback::new(move |()| profile_file_scope.refetch())
                                />
                            }
                                .into_any()
                        }
                        (
                            _,
                            Some((generation, Err(error))),
                        ) if generation == listing_generation.get() => {
                            view! {
                                <FileBrowserRequestError
                                    error
                                    context="loading a file directory failed"
                                    action_label=t_string!(i18n, files.go_home).to_owned()
                                    on_action=Callback::new(move |()| files_state.navigate(None))
                                />
                            }
                                .into_any()
                        }
                        (
                            Some(Some(Ok(ProfileFileScope::ProjectDirectories { roots }))),
                            _,
                        ) if current_directory.get().is_none() => {
                            view! { <ProfileFilterRows roots disabled /> }.into_any()
                        }
                        (
                            Some(scope),
                            Some((generation, Ok(DirectoryListing { path, parent, entries }))),
                        ) if generation == listing_generation.get() => {
                            let target = current_directory.get().unwrap_or(DirectoryTarget::Home);
                            let filter_root = match target {
                                DirectoryTarget::Project { project_id, .. } => {
                                    scope
                                        .as_ref()
                                        .and_then(|result| result.as_ref().ok())
                                        .and_then(|scope| {
                                            scope.root_for_project_path(&project_id, &path)
                                        })
                                }
                                DirectoryTarget::Home | DirectoryTarget::AbsolutePath(_) => None,
                            };
                            view! {
                                <DirectoryRows
                                    path=path
                                    parent=parent
                                    filter_root=filter_root
                                    entries=entries
                                    disabled
                                />
                            }
                                .into_any()
                        }
                        _ => ().into_any(),
                    };
                    view! {
                        <div class:opacity-45=disabled inert=disabled>
                            {content}
                        </div>
                    }
                        .into_any()
                }}
            </Transition>
        </ScreenBody>
    }
}

fn use_recursive_search(
    files_state: FilesViewState,
    active_profile_resource: crate::entities::profiles::api::query::ActiveProfileResource,
) -> RwSignal<Option<CompletedRecursiveSearch>> {
    let recursive_request =
        Memo::new(move |_| recursive_search_query(files_state, active_profile_resource));
    let recursive_results = RwSignal::<Option<CompletedRecursiveSearch>>::new(None);
    let recursive_search = LocalResource::new(move || {
        let request = recursive_request.get();
        async move {
            let request = request?;
            TimeoutFuture::new(RECURSIVE_SEARCH_DEBOUNCE_MS).await;
            if recursive_request.get_untracked().as_ref() != Some(&request) {
                return None;
            }
            let result = search_files::search_files(request.clone()).await;
            Some((request, result))
        }
    });
    let recursive_pending = files_state.recursive_search_pending();
    Effect::new(move |_| {
        recursive_pending.set(recursive_request.get().is_some());
    });
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    Effect::new(move |_| {
        let Some(Some((request, result))) = recursive_search.get() else {
            return;
        };
        if recursive_request.get_untracked().as_ref() != Some(&request) {
            return;
        }
        recursive_pending.set(false);
        match result {
            Ok(result) => recursive_results.set(Some(CompletedRecursiveSearch {
                query: request.query.as_str().to_owned(),
                result,
            })),
            Err(error) => {
                log_error("recursive file search failed", error);
                toasts.error(t_string!(i18n, files.search_failed).to_owned());
            }
        }
    });

    recursive_results
}

fn recursive_search_query(
    files_state: FilesViewState,
    active_profile_resource: crate::entities::profiles::api::query::ActiveProfileResource,
) -> Option<SearchFilesQuery> {
    if files_state.search_mode() != FileSearchMode::Recursive
        || file_search::is_absolute_query(&files_state.query().get())
    {
        return None;
    }
    let query = files_state.normalized_query()?;
    let target = files_state.current_directory().get().map_or_else(
        || active_profile_id(active_profile_resource).map(SearchFilesTarget::Profile),
        |target| Some(SearchFilesTarget::Directory(target)),
    )?;
    Some(SearchFilesQuery {
        target,
        query,
        generation: files_state.listing_generation().get(),
    })
}

fn recursive_search_is_active(files_state: FilesViewState) -> bool {
    files_state.search_mode() == FileSearchMode::Recursive
        && !file_search::is_absolute_query(&files_state.query().get())
        && files_state.normalized_query().is_some()
}

#[component]
fn FileBrowserRequestError(
    error: crate::shared::grpc::RequestError,
    context: &'static str,
    action_label: String,
    on_action: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let message =
        report_request_error(context, i18n.get_locale(), &error, list_files_error_message);
    let action = Box::new(move || {
        view! {
            <Button variant=ButtonVariant::AccentSubtle size=ButtonSize::Compact on_click=on_action>
                {action_label.clone()}
            </Button>
        }
        .into_any()
    }) as Children;

    view! { <StatusState message action=Some(action) variant=StatusStateVariant::Error /> }
}

#[derive(Clone, Eq, PartialEq)]
struct RankedProfileRoot {
    root: ProfileFileRoot,
    label: String,
    matched: Option<FileSearchMatch>,
}

#[component]
fn ProfileFilterRows(roots: Vec<ProfileFileRoot>, disabled: bool) -> impl IntoView {
    let i18n = use_i18n();
    let files_state = expect_context::<FilesViewState>();
    if roots.is_empty() {
        let active_profile_query = use_get_active_profile();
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
                active_profile_query
                    .with(|profile_result| match profile_result {
                        None => ().into_any(),
                        Some(Err(error)) => {
                            view! {
                                <StatusState
                                    message=report_request_error(
                                        "loading profiles for the file browser failed",
                                        i18n.get_locale(),
                                        error,
                                        list_profiles_error_message,
                                    )
                                    action=Some(open_settings_action())
                                    variant=StatusStateVariant::Error
                                />
                            }
                                .into_any()
                        }
                        Some(Ok(profile)) => {
                            let (message, detail) = if profile.is_some() {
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
        let query = files_state.query();
        let roots_for_rows = roots;
        let ranked_roots =
            Memo::new(move |_| ranked_profile_roots(roots_for_rows.clone(), &query.get()));
        view! {
            <Eyebrow>{move || t_string!(i18n, files.project_folders)}</Eyebrow>
            <Show when=move || {
                file_search::normalized_query(&query.get()).is_some()
                    && !file_search::is_absolute_query(&query.get())
                    && ranked_roots.get().is_empty()
            }>
                <QuietNoMatches />
            </Show>
            <For each=move || ranked_roots.get() key=|ranked| ranked.root.path.clone() let:ranked>
                {
                    let filter_root = ranked.root;
                    let path = filter_root.path.clone();
                    let project_id = filter_root.project_id;
                    let project_id_for_navigation = project_id.clone();
                    let label = ranked.label;
                    let detail = filter_root.path.clone();
                    let file_name = label.clone();
                    let label_indices = ranked
                        .matched
                        .as_ref()
                        .map(|matched| matched.name_indices().to_vec())
                        .unwrap_or_default();
                    let detail_indices = ranked
                        .matched
                        .as_ref()
                        .map(|matched| matched.location_indices().to_vec())
                        .unwrap_or_default();
                    view! {
                        <ListRow
                            test_id=test_ids::FILES_ROW.value()
                            data_file_name=file_name
                            disabled
                            on_click=Callback::new(move |()| {
                                files_state
                                    .navigate(
                                        Some(DirectoryTarget::Project {
                                            project_id: project_id_for_navigation.clone(),
                                            path: path.clone(),
                                        }),
                                    );
                            })
                        >
                            <ProjectRootMark project_id />
                            <ListItemText presentation=ListItemTextPresentation::MonospaceDetail>
                                <span>
                                    <HighlightedText
                                        text=label
                                        indices=label_indices
                                        match_test_id=test_ids::FILES_SEARCH_MATCH.value()
                                    />
                                </span>
                                <span>
                                    <HighlightedText
                                        text=detail
                                        indices=detail_indices
                                        match_test_id=test_ids::FILES_SEARCH_MATCH.value()
                                    />
                                </span>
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

fn ranked_profile_roots(roots: Vec<ProfileFileRoot>, query: &str) -> Vec<RankedProfileRoot> {
    if file_search::is_absolute_query(query) || file_search::normalized_query(query).is_none() {
        return roots
            .into_iter()
            .map(|root| RankedProfileRoot {
                label: profile_file_root_label(&root.path),
                root,
                matched: None,
            })
            .collect();
    }
    let mut ranked = roots
        .into_iter()
        .filter_map(|root| {
            let label = profile_file_root_label(&root.path);
            let matched = file_search::match_path(query, &label, &root.path)?;
            Some(RankedProfileRoot {
                root,
                label,
                matched: Some(matched),
            })
        })
        .collect::<Vec<_>>();
    ranked.sort_by(|left, right| match (&left.matched, &right.matched) {
        (Some(left), Some(right)) => right
            .kind()
            .precedence()
            .cmp(&left.kind().precedence())
            .then_with(|| right.score().cmp(&left.score())),
        _ => std::cmp::Ordering::Equal,
    });
    ranked
}

#[component]
fn RecursiveSearchRows(completed: CompletedRecursiveSearch, disabled: bool) -> impl IntoView {
    let entries = completed.result.entries;
    let reasons = completed.result.incomplete_reasons;
    let query = completed.query;

    view! {
        <SearchIncompleteNotice reasons />
        {entries.is_empty().then(|| view! { <QuietNoMatches /> })}
        <For
            each=move || entries.clone()
            key=|entry| (entry.root_path.clone(), entry.path.clone())
            let:entry
        >
            <RecursiveSearchRow entry query=query.clone() disabled />
        </For>
    }
}

#[component]
fn RecursiveSearchRow(entry: SearchFileEntry, query: String, disabled: bool) -> impl IntoView {
    let files_state = expect_context::<FilesViewState>();
    let location = entry.relative_location();
    let matched = file_search::match_path(&query, &entry.name, &entry.relative_path);
    let name_indices = matched
        .as_ref()
        .map(|matched| matched.name_indices().to_vec())
        .unwrap_or_default();
    let location_indices = matched
        .as_ref()
        .map(|matched| matched.location_indices().to_vec())
        .unwrap_or_default();
    let dir_like = entry.kind.is_dir_like();
    let openable = entry.kind.is_openable();
    let row_kind = if dir_like {
        FileIconKind::Folder
    } else {
        FileIconKind::File
    };
    let name = entry.name.clone();
    let icon_name = name.clone();
    let path = entry.path.clone();
    let project_id = entry.project_id.clone();
    let target_project_id = entry.project_id.clone();
    let aria_label = format!("{name}, {location}");

    view! {
        <ListRow
            test_id=test_ids::FILES_ROW.value()
            data_file_name=name.clone()
            aria_label
            disabled=disabled || !openable
            on_click=Callback::new(move |()| {
                if dir_like {
                    let target = target_project_id
                        .clone()
                        .map_or_else(
                            || DirectoryTarget::AbsolutePath(path.clone()),
                            |project_id| DirectoryTarget::Project {
                                project_id,
                                path: path.clone(),
                            },
                        );
                    files_state.navigate(Some(target));
                } else if openable {
                    files_state.open_file(path.clone());
                }
            })
        >
            {project_id
                .map_or_else(
                    || {
                        view! {
                            <IconTile tone=IconTileTone::Neutral>
                                <FileIcon label=icon_name kind=row_kind size=24 />
                            </IconTile>
                        }
                            .into_any()
                    },
                    |project_id| view! { <ProjectRootMark project_id /> }.into_any(),
                )}
            <ListItemText presentation=ListItemTextPresentation::MonospaceDetail>
                <span>
                    <HighlightedText
                        text=name
                        indices=name_indices
                        match_test_id=test_ids::FILES_SEARCH_MATCH.value()
                    />
                </span>
                <span>
                    <HighlightedText
                        text=location
                        indices=location_indices
                        match_test_id=test_ids::FILES_SEARCH_MATCH.value()
                    />
                </span>
            </ListItemText>
            {dir_like.then(|| view! { <Chevron /> })}
        </ListRow>
    }
}

#[component]
fn SearchIncompleteNotice(reasons: Vec<SearchFilesIncompleteReason>) -> impl IntoView {
    let i18n = use_i18n();
    let messages = reasons
        .into_iter()
        .map(|reason| match reason {
            SearchFilesIncompleteReason::DepthLimit => {
                t_string!(i18n, files.search_partial_depth).to_owned()
            }
            SearchFilesIncompleteReason::EntryLimit => {
                t_string!(i18n, files.search_partial_entries).to_owned()
            }
            SearchFilesIncompleteReason::ResultLimit => {
                t_string!(i18n, files.search_partial_results).to_owned()
            }
            SearchFilesIncompleteReason::TimeLimit => {
                t_string!(i18n, files.search_partial_time).to_owned()
            }
            SearchFilesIncompleteReason::LocationUnavailable => {
                t_string!(i18n, files.search_partial_locations).to_owned()
            }
        })
        .collect::<Vec<_>>();

    (!messages.is_empty()).then(|| {
        view! {
            <div
                data-testid=test_ids::FILES_SEARCH_NOTICE.value()
                class="my-2 rounded-lg border border-line bg-surface/70 px-2.5 py-2 text-caption text-dim"
                role="status"
            >
                {messages.into_iter().map(|message| view! { <p>{message}</p> }).collect_view()}
            </div>
        }
    })
}

#[component]
fn QuietNoMatches() -> impl IntoView {
    let i18n = use_i18n();
    view! { <p class="py-6 text-center text-sm text-faint">{t_string!(i18n, files.no_matches)}</p> }
}

#[component]
fn DirectoryRows(
    path: String,
    parent: Option<String>,
    filter_root: Option<ProfileFileRoot>,
    entries: Vec<FileEntry>,
    disabled: bool,
) -> impl IntoView {
    let i18n = use_i18n();
    let files_state = expect_context::<FilesViewState>();
    let query = files_state.query();
    let dir = path.clone();
    let entries_for_rows = entries.clone();
    let sort_order =
        expect_context::<crate::entities::files::sort_order_storage::FileSortOrderContext>();
    let project_root_for_parent = filter_root.clone();
    let project_root_for_entries = filter_root.clone();
    let unix_time_seconds_current = unix_time_seconds();
    let parent_destination = parent_directory_destination(&path, parent, filter_root.as_ref());
    let displayed_entries = Memo::new(move |_| {
        let query = query.get();
        let mut displayed = file_search::ranked_entries(&query, &entries_for_rows)
            .into_iter()
            .map(|ranked| (entries_for_rows[ranked.index].clone(), ranked.matched))
            .collect::<Vec<_>>();
        if file_search::normalized_query(&query).is_none() || file_search::is_absolute_query(&query)
        {
            sort_order.order.get().sort(&mut displayed, |(entry, _)| {
                (&entry.name, entry.kind.is_dir_like())
            });
        }
        displayed
    });

    view! {
        <FilesBreadcrumbs path=&path filter_root=filter_root.as_ref() />
        {parent_destination
            .map(|destination| {
                view! {
                    <ParentDirectoryRow
                        destination
                        project_root=project_root_for_parent.clone()
                        disabled
                    />
                }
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
        <Show when=move || {
            !entries.is_empty() && file_search::normalized_query(&query.get()).is_some()
                && !file_search::is_absolute_query(&query.get())
                && displayed_entries.get().is_empty()
        }>
            <QuietNoMatches />
        </Show>
        <For each=move || displayed_entries.get() key=|(entry, _)| entry.name.clone() let:displayed>
            {
                let (entry, matched) = displayed;
                view! {
                    <EntryRow
                        entry=entry
                        matched
                        dir=dir.clone()
                        now=unix_time_seconds_current
                        project_root=project_root_for_entries.clone()
                        disabled
                    />
                }
            }
        </For>
    }
}

#[component]
fn ParentDirectoryRow(
    destination: DirectoryDestination,
    project_root: Option<ProfileFileRoot>,
    disabled: bool,
) -> impl IntoView {
    let i18n = use_i18n();
    let files_state = expect_context::<FilesViewState>();

    view! {
        <FileSystemEntryRow
            label=".."
            detail=t_string!(i18n, files.back_to_parent).to_owned()
            kind=FileSystemRowKind::ParentDirectory
            test_id=test_ids::FILES_ROW.value()
            aria_label=t_string!(i18n, files.back_to_parent)
            disabled
            on_click=Callback::new(move |()| {
                open_files_directory(&destination, files_state, project_root.as_ref());
            })
        />
    }
}

#[component]
pub(in crate::views::files) fn FilesBreadcrumbs<'directory>(
    path: &'directory str,
    filter_root: Option<&'directory ProfileFileRoot>,
) -> impl IntoView + use<> {
    let files_state = expect_context::<FilesViewState>();
    let segments = breadcrumb_entries(path, filter_root);
    let project_root = filter_root.cloned();

    view! {
        <DirectoryBreadcrumbs
            entries=segments
            test_id=test_ids::FILES_BREADCRUMB.value()
            on_navigate=Callback::new(move |destination| {
                open_files_directory(&destination, files_state, project_root.as_ref());
            })
        />
    }
}

/// Renders a directory entry. Unsupported entry kinds are disabled.
#[component]
fn EntryRow(
    entry: FileEntry,
    matched: Option<FileSearchMatch>,
    dir: String,
    now: u64,
    project_root: Option<ProfileFileRoot>,
    disabled: bool,
) -> impl IntoView {
    let i18n = use_i18n();
    let locale = i18n.get_locale_untracked();
    let files_state = expect_context::<FilesViewState>();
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
    let label_match_indices = matched
        .map(|matched| matched.name_indices().to_vec())
        .unwrap_or_default();

    view! {
        <FileSystemEntryRow
            label
            detail=meta
            kind
            test_id=test_ids::FILES_ROW.value()
            disabled=disabled || !openable
            label_match_indices
            match_test_id=test_ids::FILES_SEARCH_MATCH.value()
            on_click=Callback::new(move |()| {
                if dir_like {
                    files_state
                        .navigate(Some(directory_target(full.clone(), project_root.as_ref())));
                } else if openable {
                    files_state.open_file(full.clone());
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
    path: &str,
    parent: Option<String>,
    filter_root: Option<&ProfileFileRoot>,
) -> Option<DirectoryDestination> {
    if filter_root.is_some_and(|root| root.path == path) {
        return Some(DirectoryDestination::Collection);
    }
    parent.map(DirectoryDestination::Directory)
}

fn open_files_directory(
    destination: &DirectoryDestination,
    files_state: FilesViewState,
    project_root: Option<&ProfileFileRoot>,
) {
    match destination {
        DirectoryDestination::Collection => files_state.navigate(None),
        DirectoryDestination::Directory(path) => {
            files_state.navigate(Some(directory_target(path.clone(), project_root)));
        }
    }
}

fn directory_target(path: String, project_root: Option<&ProfileFileRoot>) -> DirectoryTarget {
    match project_root {
        Some(project_root) => DirectoryTarget::Project {
            project_id: project_root.project_id.clone(),
            path,
        },
        None => DirectoryTarget::AbsolutePath(path),
    }
}

fn breadcrumb_entries(
    path: &str,
    filter_root: Option<&ProfileFileRoot>,
) -> Vec<DirectoryBreadcrumb> {
    let Some(filter_root) = filter_root else {
        return absolute_directory_breadcrumbs(path);
    };

    let mut entries = vec![
        DirectoryBreadcrumb::collection("files"),
        DirectoryBreadcrumb::directory(
            profile_file_root_label(&filter_root.path),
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

fn profile_file_root_label(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("/")
        .to_string()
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

#[cfg(test)]
mod tests {
    use mimux_models::ProjectId;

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
        let filter_root = ProfileFileRoot {
            project_id: ProjectId::try_new("WORK").unwrap(),
            path: "/srv/work".into(),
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
        let filter_root = ProfileFileRoot {
            project_id: ProjectId::try_new("WORK").unwrap(),
            path: "/srv/work".into(),
        };

        assert_eq!(
            parent_directory_destination("/srv/work", Some("/srv".into()), Some(&filter_root),),
            Some(DirectoryDestination::Collection),
        );
        assert_eq!(
            parent_directory_destination(
                "/srv/work/src",
                Some("/srv/work".into()),
                Some(&filter_root),
            ),
            Some(DirectoryDestination::Directory("/srv/work".into())),
        );
        assert_eq!(parent_directory_destination("/", None, None), None);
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
