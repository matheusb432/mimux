//! Files directory listing, navigation, and presentation.
use std::{pin::pin, sync::Arc};

use futures_channel::oneshot;
use futures_util::future::{Either, select};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, list_files_error_message, list_profiles_error_message, use_i18n};
use mimux_models::{FileSearchMatch, FileSearchMatcher, FileSearchQuery, UploadDirectoryPath};
use mimux_ui_contracts::test_ids;
use num_traits::ToPrimitive as _;

use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        device_time::device_time,
        grpc::report_request_error,
        ui::{
            button::{Button, ButtonSize, ButtonVariant},
            chevron::Chevron,
            eyebrow::Eyebrow,
            file_icon::{FileIcon, FileIconKind},
            file_size::format_file_size,
            file_system_browser::{
                DirectoryBreadcrumb, DirectoryBreadcrumbs, DirectoryDestination, FileNameLabel,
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
    views::{
        files::{
            api::{
                file_search,
                get_profile_file_scope::{
                    ProfileFileRoot, ProfileFileScope, use_active_profile_file_scope,
                },
                list_directory,
                list_directory::{DirectoryListing, DirectoryTarget, FileEntry, FileEntryKind},
                search_files,
                search_files::{
                    SearchFileEntry, SearchFilesIncompleteReason, SearchFilesQuery,
                    SearchFilesResult, SearchFilesTarget,
                },
            },
            audio_playback::AudioPlayButton,
            directory_pages::{DirectoryPages, PageLoadState, use_directory_pages},
            files_route::{FilesRoute, FilesRouteContext},
            files_tour,
            files_view_state::{FileSearchMode, FilesViewState},
            ui::project_root_mark::ProjectRootMark,
            upload_file::{
                UploadDestination, UploadFileAction, UploadFileControl, UploadTestIds,
                constraints::use_upload_file_constraints,
            },
        },
        profiles::api::query::{active_profile_id, use_get_active_profile},
    },
};

const FILE_SEARCH_DEBOUNCE_MS: u32 = 300;

#[derive(Clone, Debug, Eq, PartialEq)]
struct CompletedFileSearch {
    request: SearchFilesQuery,
    result: SearchFilesResult,
}

#[derive(Clone, Copy)]
struct ServerSearch {
    request: Memo<Option<SearchFilesQuery>>,
    completed: RwSignal<Option<CompletedFileSearch>>,
    failure: RwSignal<Option<(SearchFilesQuery, crate::shared::grpc::RequestError)>>,
    retry: Callback<()>,
}

#[component]
pub(in crate::views::files) fn FileBrowser() -> impl IntoView {
    let files_state = expect_context::<FilesViewState>();
    let current_directory = expect_context::<FilesRouteContext>().current_directory();
    let listing_generation = files_state.listing_generation();
    let active_profile_resource = use_get_active_profile();
    let profile_file_scope =
        use_active_profile_file_scope(active_profile_resource, listing_generation);
    let directory_request = Memo::new(move |_| list_directory::ListDirectory {
        show_hidden_files: files_state.show_hidden_files(),
        target: files_state
            .directory_target(current_directory.get().unwrap_or(DirectoryTarget::Home)),
        generation: listing_generation.get(),
    });
    let listing = list_directory::use_list_directory(move || directory_request.get());
    let (pages, load_more) = use_directory_pages(directory_request, listing);
    let folder_incomplete = Memo::new(move |_| {
        let profile_roots = current_directory.get().is_none()
            && matches!(
                profile_file_scope.get(),
                Some(Some(Ok(ProfileFileScope::ProjectDirectories { .. })))
            );
        !profile_roots
            && pages.with(|pages| {
                pages
                    .as_ref()
                    .and_then(|pages| pages.listing(&directory_request.get()))
                    .is_none_or(|listing| listing.next_page_token.is_some())
            })
    });
    let search = use_server_search(files_state, active_profile_resource, folder_incomplete);
    let pending = files_state.server_search_pending();
    let i18n = use_i18n();
    let on_scroll = Callback::new(move |event: leptos::ev::Event| {
        if search.request.get_untracked().is_some() {
            return;
        }
        let scroll = event_target::<web_sys::HtmlElement>(&event);
        let near_bottom =
            scroll.scroll_height() - scroll.scroll_top() - scroll.client_height() <= 96;
        let ready = pages.with_untracked(|pages| {
            pages.as_ref().is_some_and(|pages| {
                matches!(pages.load_state(), PageLoadState::Ready)
                    && pages
                        .listing(&directory_request.get_untracked())
                        .is_some_and(|listing| listing.next_page_token.is_some())
            })
        });
        if near_bottom && ready {
            load_more.run(());
        }
    });

    view! {
        <ScreenBody
            attr:data-tour=files_tour::LISTING_ANCHOR.value()
            presentation=ScreenBodyPresentation::Files
            on_scroll
        >
            <Transition fallback=|| ()>
                {move || {
                    if let Some(request) = search.request.get() {
                        if let Some((failed_request, error)) = search.failure.get()
                            && failed_request == request
                        {
                            return view! {
                                <FileBrowserRequestError
                                    error
                                    context="searching files failed"
                                    action_label=t_string!(i18n, common.retry).to_owned()
                                    on_action=search.retry
                                />
                            }
                                .into_any();
                        }
                        if let Some(completed) = search.completed.get()
                            && completed.request.target == request.target
                            && completed.request.generation == request.generation
                            && completed.request.folder_only == request.folder_only
                            && completed.request.show_hidden_files == request.show_hidden_files
                            && (completed.request == request || pending.get())
                        {
                            return view! { <ServerSearchRows completed disabled=pending.get() /> }
                                .into_any();
                        }
                        return ().into_any();
                    }
                    view! {
                        <FileBrowserDirectory
                            directory_request
                            listing
                            pages
                            profile_file_scope
                            load_more
                        />
                    }
                        .into_any()
                }}
            </Transition>
        </ScreenBody>
    }
}

#[component]
fn FileBrowserDirectory(
    directory_request: Memo<list_directory::ListDirectory>,
    listing: list_directory::DirectoryListingResource,
    pages: Signal<Option<Arc<DirectoryPages>>>,
    profile_file_scope: crate::views::files::api::get_profile_file_scope::ProfileFileScopeResource,
    load_more: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = expect_context::<FilesRouteContext>();
    let current_directory = navigation.current_directory();
    // Loading another page changes only the entries, so the rows stay mounted and new ones append.
    let directory = listing_memo(pages, directory_request, |listing| {
        listing.map(|listing| (listing.path.clone(), listing.parent.clone()))
    });
    let entries = listing_memo(pages, directory_request, |listing| {
        listing.map_or_default(|listing| listing.entries.clone())
    });
    let has_more = listing_memo(pages, directory_request, |listing| {
        listing.is_some_and(|listing| listing.next_page_token.is_some())
    });
    move || {
        // A Transition may finish a queued render while its workspace section is closing.
        let (Some(scope), Some(current_listing)) =
            (profile_file_scope.try_get(), listing.try_get())
        else {
            return ().into_any();
        };
        match (scope, current_listing) {
            (Some(Some(Err(error))), _) => view! {
                <FileBrowserRequestError
                    error
                    context="loading a profile file scope failed"
                    action_label=t_string!(i18n, common.retry).to_owned()
                    on_action=Callback::new(move |()| profile_file_scope.refetch())
                />
            }
            .into_any(),
            (Some(Some(Ok(ProfileFileScope::ProjectDirectories { roots }))), _)
                if current_directory.get().is_none() =>
            {
                view! { <ProfileFilterRows roots disabled=false /> }.into_any()
            }
            (_, Some((request, Err(error)))) if request == directory_request.get() => view! {
                <FileBrowserRequestError
                    error
                    context="loading a file directory failed"
                    action_label=t_string!(i18n, common.retry).to_owned()
                    on_action=Callback::new(move |()| listing.refetch())
                />
            }
            .into_any(),
            (Some(_), _) => {
                let Some((path, parent)) = directory.get() else {
                    return ().into_any();
                };
                // A refreshed listing mounts anew, so its rows' ages count from the refresh.
                directory_request.track();
                let filter_root = match navigation.current.get() {
                    Some(FilesRoute::Directory(directory)) => directory.project_root(),
                    Some(FilesRoute::Root) | None => None,
                };
                view! {
                    <DirectoryRows path parent filter_root entries=entries.into() disabled=false />
                    <DirectoryPageStatus pages has_more=has_more.into() retry=load_more />
                }
                .into_any()
            }
            _ => ().into_any(),
        }
    }
}

fn listing_memo<T: PartialEq + Send + Sync + 'static>(
    pages: Signal<Option<Arc<DirectoryPages>>>,
    directory_request: Memo<list_directory::ListDirectory>,
    read: impl Fn(Option<&DirectoryListing>) -> T + Send + Sync + 'static,
) -> Memo<T> {
    Memo::new(move |_| {
        pages.with(|pages| {
            read(
                pages
                    .as_ref()
                    .and_then(|pages| pages.listing(&directory_request.get())),
            )
        })
    })
}

#[component]
fn DirectoryPageStatus(
    pages: Signal<Option<Arc<DirectoryPages>>>,
    has_more: Signal<bool>,
    retry: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    move || match pages.with(|pages| pages.as_ref().map(|pages| pages.load_state().clone())) {
        Some(PageLoadState::Failed(_)) => view! {
            <div class="files-page-error" role="status">
                <p class="files-page-error-message">{t_string!(i18n, files.page_failed)}</p>
                <Button variant=ButtonVariant::AccentSubtle size=ButtonSize::Compact on_click=retry>
                    {t_string!(i18n, common.retry)}
                </Button>
            </div>
        }
        .into_any(),
        Some(PageLoadState::Ready) if has_more.get() => view! {
            <p class="files-more-entries" role="status">
                {t_string!(i18n, files.more_entries)}
            </p>
        }
        .into_any(),
        Some(PageLoadState::Loading | PageLoadState::Ready) | None => ().into_any(),
    }
}

fn use_server_search(
    files_state: FilesViewState,
    active_profile_resource: crate::views::profiles::api::query::ActiveProfileMemo,
    folder_incomplete: Memo<bool>,
) -> ServerSearch {
    let current_directory = expect_context::<FilesRouteContext>().current_directory();
    let request = Memo::new(move |_| {
        server_search_query(
            files_state,
            active_profile_resource,
            current_directory.get(),
            folder_incomplete.get(),
        )
    });
    let completed = RwSignal::<Option<CompletedFileSearch>>::new(None);
    let failure = RwSignal::new(None);
    let retry_generation = RwSignal::new(0_u64);
    let fetching = files_state.server_search_fetching();
    on_cleanup(move || fetching.set(false));
    // Dropping a search's sender cancels it, which aborts its request, because a resource runs
    // its next search only after the previous one finishes.
    let in_flight = StoredValue::new_local(None::<(SearchFilesQuery, oneshot::Sender<()>)>);
    let resource = LocalResource::new(move || {
        let query = request.get();
        retry_generation.track();
        let (cancel, cancelled) = oneshot::channel::<()>();
        in_flight.set_value(query.clone().map(|query| (query, cancel)));
        async move {
            let search = debounced_search(query?, request, fetching);
            match select(pin!(search), cancelled).await {
                Either::Left((result, _)) => result,
                Either::Right(_) => None,
            }
        }
    });
    let pending = files_state.server_search_pending();
    Effect::new(move |_| {
        retry_generation.track();
        let current = request.get();
        pending.set(current.is_some());
        fetching.set(false);
        failure.set(None);
        in_flight.update_value(|in_flight| {
            if in_flight
                .as_ref()
                .is_some_and(|(query, _)| current.as_ref() != Some(query))
            {
                *in_flight = None;
            }
        });
    });
    Effect::new(move |_| {
        let Some(Some((query, result))) = resource.get() else {
            return;
        };
        if request.get_untracked().as_ref() != Some(&query) {
            return;
        }
        pending.set(false);
        fetching.set(false);
        match result {
            Ok(result) => completed.set(Some(CompletedFileSearch {
                request: query,
                result,
            })),
            Err(error) => failure.set(Some((query, error))),
        }
    });
    ServerSearch {
        request,
        completed,
        failure,
        retry: Callback::new(move |()| {
            retry_generation.update(|value| *value = value.wrapping_add(1));
        }),
    }
}

async fn debounced_search(
    query: SearchFilesQuery,
    request: Memo<Option<SearchFilesQuery>>,
    fetching: RwSignal<bool>,
) -> Option<(
    SearchFilesQuery,
    Result<SearchFilesResult, crate::shared::grpc::RequestError>,
)> {
    TimeoutFuture::new(FILE_SEARCH_DEBOUNCE_MS).await;
    if request.try_get_untracked().flatten().as_ref() != Some(&query) {
        return None;
    }
    fetching.set(true);
    let result = search_files::search_files(query.clone()).await;
    Some((query, result))
}

fn server_search_query(
    files_state: FilesViewState,
    active_profile_resource: crate::views::profiles::api::query::ActiveProfileMemo,
    current_directory: Option<DirectoryTarget>,
    folder_incomplete: bool,
) -> Option<SearchFilesQuery> {
    let folder_only = files_state.search_mode() == FileSearchMode::Folder;
    if (folder_only && !folder_incomplete)
        || file_search::is_absolute_query(&files_state.query().get())
    {
        return None;
    }
    let query = files_state.normalized_query()?;
    let target = current_directory.map_or_else(
        || {
            if folder_only {
                Some(SearchFilesTarget::Directory(DirectoryTarget::Home))
            } else {
                active_profile_id(active_profile_resource).map(SearchFilesTarget::Profile)
            }
        },
        |target| Some(SearchFilesTarget::Directory(target)),
    )?;
    Some(SearchFilesQuery {
        target,
        query,
        folder_only,
        show_hidden_files: files_state.show_hidden_files(),
        generation: files_state.listing_generation().get(),
    })
}

#[component]
fn FileBrowserRequestError(
    error: crate::shared::grpc::RequestError,
    context: &'static str,
    action_label: String,
    on_action: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let message = report_request_error(context, i18n.get_locale(), &error, |locale, error| {
        list_files_error_message(locale, error, device_time(locale))
    });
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
    let navigation = expect_context::<FilesRouteContext>();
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
                                    {detail
                                        .map(|detail| {
                                            view! { <p class="files-root-notice-detail">{detail}</p> }
                                        })}
                                    <div class="files-root-notice-action">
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
                    && ranked_roots.with(Vec::is_empty)
            }>
                <QuietNoMatches />
            </Show>
            <For each=move || ranked_roots.get() key=ranked_profile_root_key let:ranked>
                {
                    let filter_root = ranked.root;
                    let path = filter_root.path.clone();
                    let project_id = filter_root.project_id;
                    let project_root = ProfileFileRoot {
                        project_id: project_id.clone(),
                        path: path.clone(),
                    };
                    let label = ranked.label;
                    let detail = filter_root.path.clone();
                    let file_name = label.clone();
                    let label_indices = ranked
                        .matched
                        .as_ref()
                        .map_or_default(|matched| matched.name_indices().to_vec());
                    let detail_indices = ranked
                        .matched
                        .as_ref()
                        .map_or_default(|matched| matched.location_indices().to_vec());
                    view! {
                        <ListRow
                            test_id=test_ids::FILES_ROW.value()
                            data_file_name=file_name
                            disabled
                            on_click=Callback::new(move |()| {
                                navigation.open_directory(path.clone(), Some(project_root.clone()));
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

/// A match's highlighted characters in a row's name and its location.
type MatchIndices = (Vec<usize>, Vec<usize>);

/// Rows render their match once, so a changed highlight replaces its row.
fn ranked_profile_root_key(ranked: &RankedProfileRoot) -> (String, Option<MatchIndices>) {
    (
        ranked.root.path.clone(),
        ranked.matched.as_ref().map(|matched| {
            (
                matched.name_indices().to_vec(),
                matched.location_indices().to_vec(),
            )
        }),
    )
}

fn ranked_profile_roots(roots: Vec<ProfileFileRoot>, query: &str) -> Vec<RankedProfileRoot> {
    let query = if file_search::is_absolute_query(query) {
        None
    } else {
        FileSearchQuery::try_new(query.to_owned()).ok()
    };
    let Some(query) = query else {
        return roots
            .into_iter()
            .map(|root| RankedProfileRoot {
                label: profile_file_root_label(&root.path),
                root,
                matched: None,
            })
            .collect();
    };
    let search = FileSearchMatcher::default();
    let mut ranked = roots
        .into_iter()
        .filter_map(|root| {
            let label = profile_file_root_label(&root.path);
            let matched = search.match_path(&query, &label, &root.path)?;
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
fn ServerSearchRows(completed: CompletedFileSearch, disabled: bool) -> impl IntoView {
    let entries = completed.result.entries;
    let reasons = completed.result.incomplete_reasons;
    let query = completed.request.query;

    view! {
        <SearchIncompleteNotice reasons />
        {entries.is_empty().then(|| view! { <QuietNoMatches /> })}
        <For
            each=move || entries.clone()
            key=|entry| (entry.root_path.clone(), entry.path.clone())
            let:entry
        >
            <ServerSearchRow entry query=query.clone() disabled />
        </For>
    }
}

#[component]
fn ServerSearchRow(
    entry: SearchFileEntry,
    query: FileSearchQuery,
    disabled: bool,
) -> impl IntoView {
    let files_state = expect_context::<FilesViewState>();
    let navigation = expect_context::<FilesRouteContext>();
    let location = entry.relative_location();
    let matched =
        FileSearchMatcher::default().match_path(&query, &entry.name, &entry.relative_path);
    let name_indices = matched
        .as_ref()
        .map_or_default(|matched| matched.name_indices().to_vec());
    let location_indices = matched
        .as_ref()
        .map_or_default(|matched| matched.location_indices().to_vec());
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
    let project_root = entry.project_id.clone().map(|project_id| ProfileFileRoot {
        project_id,
        path: entry.root_path.clone(),
    });
    let aria_label = format!("{name}, {location}");
    let audio_path = (!dir_like && openable).then(|| path.clone());

    view! {
        <div class="files-entry">
            <ListRow
                test_id=test_ids::FILES_ROW.value()
                data_file_name=name.clone()
                aria_label
                disabled=disabled || !openable
                on_click=Callback::new(move |()| {
                    if dir_like {
                        navigation.open_directory(path.clone(), project_root.clone());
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
                    <FileNameLabel
                        name
                        match_indices=name_indices
                        match_test_id=test_ids::FILES_SEARCH_MATCH.value()
                    />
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
            {audio_path.map(|path| view! { <AudioPlayButton path disabled /> })}
        </div>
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
                class="files-search-incomplete-notice"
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
    view! { <p class="files-no-matches">{t_string!(i18n, files.no_matches)}</p> }
}

#[component]
fn DirectoryRows(
    path: String,
    parent: Option<String>,
    filter_root: Option<ProfileFileRoot>,
    entries: Signal<Vec<FileEntry>>,
    disabled: bool,
) -> impl IntoView {
    let files_state = expect_context::<FilesViewState>();
    let query = files_state.query();
    let dir = path.clone();
    let entries_empty = Memo::new(move |_| entries.with(Vec::is_empty));
    let sort_order =
        expect_context::<crate::views::files::sort_order_storage::FileSortOrderContext>();
    let project_root_for_parent = filter_root.clone();
    let project_root_for_entries = filter_root.clone();
    let unix_time_seconds_current = unix_time_seconds();
    let parent_destination = parent_directory_destination(&path, parent, filter_root.as_ref());
    let displayed_entries = Memo::new(move |_| {
        let query = query.get();
        let mut displayed = entries.with(|entries| {
            file_search::ranked_entries(&query, entries)
                .into_iter()
                .map(|ranked| (entries[ranked.index].clone(), ranked.matched))
                .collect::<Vec<_>>()
        });
        if file_search::normalized_query(&query).is_none() || file_search::is_absolute_query(&query)
        {
            sort_order.order.get().sort(&mut displayed, |(entry, _)| {
                (&entry.name, entry.kind.is_dir_like(), entry.modified)
            });
        }
        displayed
    });

    view! {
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
        <Show when=move || entries_empty.get()>
            <EmptyDirectory path=path.clone() />
        </Show>
        <Show when=move || {
            !entries_empty.get() && file_search::normalized_query(&query.get()).is_some()
                && !file_search::is_absolute_query(&query.get())
                && displayed_entries.with(Vec::is_empty)
        }>
            <QuietNoMatches />
        </Show>
        <For each=move || displayed_entries.get() key=displayed_entry_key let:displayed>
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

/// Rows render their entry and match once, so a changed entry or highlight replaces its row.
fn displayed_entry_key(
    (entry, matched): &(FileEntry, Option<FileSearchMatch>),
) -> (FileEntry, Option<Vec<usize>>) {
    (
        entry.clone(),
        matched
            .as_ref()
            .map(|matched| matched.name_indices().to_vec()),
    )
}

/// Why a directory listing with no visible entries shows as empty.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EmptyDirectoryReason {
    NoMatches,
    NoUploads,
    /// The unfiltered listing is still loading.
    Checking,
    Empty,
    HiddenByFilters,
    /// The unfiltered listing failed.
    Unknown,
}

impl EmptyDirectoryReason {
    fn message(self, locale: Locale) -> &'static str {
        match self {
            Self::NoMatches => td_string!(locale, files.no_matches),
            Self::NoUploads => td_string!(locale, files.no_uploads),
            Self::Checking | Self::Unknown => td_string!(locale, files.empty_listing),
            Self::Empty => td_string!(locale, files.empty_directory),
            Self::HiddenByFilters => td_string!(locale, files.empty_filtered),
        }
    }

    fn detail(self, locale: Locale) -> Option<&'static str> {
        (self == Self::HiddenByFilters).then(|| td_string!(locale, files.empty_filtered_help))
    }
}

/// Whether the visible listing may omit entries that the unfiltered listing includes.
const fn listing_may_hide_entries(show_hidden_files: bool, project_filtered: bool) -> bool {
    !show_hidden_files || project_filtered
}

#[component]
fn EmptyDirectory(path: String) -> impl IntoView {
    let i18n = use_i18n();
    let files_state = expect_context::<FilesViewState>();
    let route = expect_context::<FilesRouteContext>().current.get();
    let (upload_project, project_filtered) = match &route {
        Some(FilesRoute::Directory(directory)) if directory.is_uploads() => {
            (directory.project().map(|(id, _)| id.clone()), false)
        }
        Some(FilesRoute::Directory(directory)) => (None, directory.project().is_some()),
        Some(FilesRoute::Root) | None => (None, false),
    };
    let is_uploads = upload_project.is_some();
    let unfiltered_path = path.clone();
    let destination =
        UploadDirectoryPath::try_new(path.into())
            .ok()
            .map(|path| match upload_project {
                Some(project_id) => UploadDestination::Project { project_id, path },
                None => UploadDestination::Directory(path),
            });
    let destination = Signal::derive(move || destination.clone());
    let control = UploadFileControl::new("files-empty-upload");
    let constraints = use_upload_file_constraints();
    view! {
        <div data-testid=test_ids::FILES_EMPTY_DIRECTORY
            .value()>
            {move || {
                let reason = if files_state.normalized_query().is_some() {
                    EmptyDirectoryReason::NoMatches
                } else if is_uploads {
                    EmptyDirectoryReason::NoUploads
                } else if listing_may_hide_entries(
                    files_state.show_hidden_files(),
                    project_filtered,
                ) {
                    return view! {
                        <UnfilteredEmptyDirectoryStatus path=unfiltered_path.clone() control />
                    }
                        .into_any();
                } else {
                    EmptyDirectoryReason::Empty
                };
                empty_directory_status(i18n.get_locale(), reason, control)
            }}
        </div>
        <UploadFileAction
            directory=destination
            constraints
            control
            test_ids=UploadTestIds::EMPTY_DIRECTORY
        />
    }
}

/// Distinguishes an empty directory from one whose entries are all hidden by visibility filters.
#[component]
fn UnfilteredEmptyDirectoryStatus(path: String, control: UploadFileControl) -> impl IntoView {
    let i18n = use_i18n();
    let generation = expect_context::<FilesViewState>().listing_generation();
    let unfiltered = list_directory::use_list_directory(move || list_directory::ListDirectory {
        target: DirectoryTarget::AbsolutePath(path.clone()),
        generation: generation.get(),
        show_hidden_files: true,
    });
    move || {
        let reason = match unfiltered.get() {
            None => EmptyDirectoryReason::Checking,
            Some((_, Ok(listing))) if listing.entries.is_empty() => EmptyDirectoryReason::Empty,
            Some((_, Ok(_))) => EmptyDirectoryReason::HiddenByFilters,
            Some((_, Err(_))) => EmptyDirectoryReason::Unknown,
        };
        empty_directory_status(i18n.get_locale(), reason, control)
    }
}

fn empty_directory_status(
    locale: Locale,
    reason: EmptyDirectoryReason,
    control: UploadFileControl,
) -> AnyView {
    view! {
        <StatusState
            message=reason.message(locale)
            detail=reason.detail(locale).map(str::to_owned)
            variant=StatusStateVariant::Empty
            action=Some(
                Box::new(move || {
                    view! {
                        <Button
                            variant=ButtonVariant::AccentSubtle
                            size=ButtonSize::Compact
                            test_id="files-empty-upload"
                            disabled=Signal::derive(move || !control.is_available())
                            on_click=Callback::new(move |()| {
                                control.open();
                            })
                        >
                            {td_string!(locale, files.upload)}
                        </Button>
                    }
                        .into_any()
                }),
            )
        />
    }
    .into_any()
}

#[component]
fn ParentDirectoryRow(
    destination: DirectoryDestination,
    project_root: Option<ProfileFileRoot>,
    disabled: bool,
) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = expect_context::<FilesRouteContext>();

    view! {
        <FileSystemEntryRow
            label=".."
            detail=t_string!(i18n, files.back_to_parent).to_owned()
            kind=FileSystemRowKind::ParentDirectory
            test_id=test_ids::FILES_ROW.value()
            aria_label=t_string!(i18n, files.back_to_parent)
            disabled
            on_click=Callback::new(move |()| {
                open_files_directory(&destination, navigation, project_root.as_ref());
            })
        />
    }
}

#[component]
pub(in crate::views::files) fn FilesBreadcrumbs() -> impl IntoView {
    let navigation = expect_context::<FilesRouteContext>();
    move || match navigation.current.get() {
        Some(FilesRoute::Root) | None => None,
        Some(FilesRoute::Directory(directory)) => {
            let project_root = directory.project_root();
            let segments = breadcrumb_entries(directory.path(), project_root.as_ref());
            Some(view! {
                <DirectoryBreadcrumbs
                    entries=segments
                    test_id=test_ids::FILES_BREADCRUMB.value()
                    on_navigate=Callback::new(move |destination| {
                        open_files_directory(&destination, navigation, project_root.as_ref());
                    })
                />
            })
        }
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
    let navigation = expect_context::<FilesRouteContext>();
    let full = join_directory_path(&dir, &entry.name);
    let dir_like = entry.kind.is_dir_like();
    let openable = entry.kind.is_openable();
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
    let audio_path = (!dir_like && openable).then(|| full.clone());
    let label_match_indices = matched.map_or_default(|matched| matched.name_indices().to_vec());

    view! {
        <div class="files-entry">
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
                        navigation.open_directory(full.clone(), project_root.clone());
                    } else if openable {
                        files_state.open_file(full.clone());
                    }
                })
            />
            {audio_path.map(|path| view! { <AudioPlayButton path disabled /> })}
        </div>
    }
}

/// Returns Unix time from the browser clock, which is available on the WASM target.
fn unix_time_seconds() -> u64 {
    (js_sys::Date::now() / 1000.0).to_u64().unwrap_or(0)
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
    navigation: FilesRouteContext,
    project_root: Option<&ProfileFileRoot>,
) {
    match destination {
        DirectoryDestination::Collection => navigation.navigate.run(FilesRoute::Root),
        DirectoryDestination::Directory(path) => {
            navigation.open_directory(path.clone(), project_root.cloned());
        }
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
    let root = filter_root.path.trim_end_matches('/');
    let Some(relative) = path
        .strip_prefix(root)
        .and_then(|relative| relative.strip_prefix('/'))
    else {
        return entries;
    };
    let mut full_path = root.to_owned();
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
            project_id: ProjectId::try_new("WORK".to_owned()).unwrap(),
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
    fn crumbs_walk_children_of_separator_terminated_filter_roots() {
        for (root, path, child) in [
            ("/", "/srv/api", "srv"),
            ("C:/", "C:/Users/api", "Users"),
            ("//nas/share/", "//nas/share/src/api", "src"),
        ] {
            let filter_root = ProfileFileRoot {
                project_id: ProjectId::try_new("WORK".to_owned()).unwrap(),
                path: root.into(),
            };
            let entries = breadcrumb_entries(path, Some(&filter_root));
            assert_eq!(entries.len(), 4, "{root}");
            assert_eq!(
                entries[2],
                DirectoryBreadcrumb::directory(child, format!("{root}{child}"))
            );
            assert_eq!(entries[3], DirectoryBreadcrumb::directory("api", path));
            assert_eq!(breadcrumb_entries(root, Some(&filter_root)).len(), 2);
        }
    }

    #[test]
    fn parent_navigation_returns_to_the_filter_or_parent_directory() {
        let filter_root = ProfileFileRoot {
            project_id: ProjectId::try_new("WORK".to_owned()).unwrap(),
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
    fn directory_rows_are_replaced_when_their_entry_or_highlight_changes() {
        let entry = FileEntry {
            name: "banana".into(),
            kind: FileEntryKind::File,
            size: Some(1),
            modified: Some(10),
        };
        let search = FileSearchMatcher::default();
        let matched = |query: &str| {
            search.match_path(
                &FileSearchQuery::try_new(query.to_owned()).unwrap(),
                "banana",
                "banana",
            )
        };
        let key = displayed_entry_key(&(entry.clone(), matched("a")));

        assert_eq!(key, displayed_entry_key(&(entry.clone(), matched("a"))));
        assert_ne!(key, displayed_entry_key(&(entry.clone(), matched("an"))));
        assert_ne!(
            key,
            displayed_entry_key(&(
                FileEntry {
                    size: Some(2),
                    ..entry
                },
                matched("a")
            ))
        );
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
