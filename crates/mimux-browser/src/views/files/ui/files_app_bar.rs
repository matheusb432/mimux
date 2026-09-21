//! Files app-bar profile state and interaction controls.
use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{FILE_SEARCH_QUERY_CHARACTERS_MAX, ProfileFileFilter, ProjectId};
use mimux_ui_contracts::test_ids;

use crate::{
    shared::ui::{
        app_bar::AppBar,
        header_icon_button::HeaderIconButton,
        loading_ping::LoadingPing,
        lucide_icon::LucideIcon,
        page_title::PageTitleHelp,
        search_input::{
            SearchInput, SearchInputController, SearchInputTrigger, use_search_input_with_open,
        },
        text_input::TextInputSize,
    },
    views::{
        files::{
            api::{
                file_search,
                get_profile_file_scope::{
                    use_active_profile_file_scope, use_profile_scope_fetching,
                },
                list_directory,
                list_directory::DirectoryTarget,
            },
            files_route::{FilesRoute, FilesRouteContext},
            files_view_state::{FileSearchMode, FilesViewState, active_profile_file_filter},
            read_file,
            ui::{files_options_menu::FilesOptionsMenu, project_root_mark::ProjectRootMark},
        },
        profiles::api::query::use_get_active_profile,
    },
};

#[derive(Clone, Eq, PartialEq)]
struct FilesAppBarDirectory {
    path: String,
    title: String,
    project_id: Option<ProjectId>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(in crate::views::files) enum ProfileFetchState {
    Loading,
    Failed,
    Ready,
}

impl ProfileFetchState {
    const fn is_ready(self) -> bool {
        matches!(self, Self::Ready)
    }
}

#[component]
pub(in crate::views::files) fn FilesAppBar(
    profile_fetch_state: Memo<ProfileFetchState>,
    #[prop(optional_no_strip)] on_back: Option<Callback<()>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let profiles_ready = move || profile_fetch_state.get().is_ready();
    let files_state = expect_context::<FilesViewState>();
    let search = use_search_input_with_open(files_state.search_open());

    Effect::new(move |_| {
        if !profiles_ready() {
            search.dismiss();
        }
    });

    view! {
        <AppBar title=t_string!(i18n, files.title) title_visually_hidden=true>
            <div class="relative h-11 w-full">
                <FilesAppBarContent profile_fetch_state search on_back />

                <Show when=profiles_ready>
                    <FilesSearchForm search />
                </Show>
            </div>
        </AppBar>
    }
}

#[component]
fn FilesAppBarContent(
    profile_fetch_state: Memo<ProfileFetchState>,
    search: SearchInputController,
    #[prop(optional_no_strip)] on_back: Option<Callback<()>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let files_state = expect_context::<FilesViewState>();
    let navigation = expect_context::<FilesRouteContext>();
    let current_directory = navigation.current_directory();
    let listing_generation = files_state.listing_generation();
    let active_profile_resource = use_get_active_profile();
    let profile_file_scope =
        use_active_profile_file_scope(active_profile_resource, listing_generation);
    let profile_scope_fetching =
        use_profile_scope_fetching(active_profile_resource, listing_generation);
    let file_fetching = read_file::use_file_fetching(move || files_state.viewing().get());
    let listing = list_directory::use_list_directory(move || list_directory::ListDirectory {
        show_hidden_files: files_state.show_hidden_files(),
        target: files_state
            .directory_target(current_directory.get().unwrap_or(DirectoryTarget::Home)),
        generation: listing_generation.get(),
    });
    let listing_fetching =
        list_directory::use_directory_fetching(move || list_directory::ListDirectory {
            show_hidden_files: files_state.show_hidden_files(),
            target: files_state
                .directory_target(current_directory.get().unwrap_or(DirectoryTarget::Home)),
            generation: listing_generation.get(),
        });
    let directory = Memo::new(move |_| match navigation.current.get() {
        Some(FilesRoute::Root) | None => None,
        Some(FilesRoute::Directory(directory)) => Some(FilesAppBarDirectory {
            path: directory.path().to_owned(),
            title: directory.title().to_owned(),
            project_id: directory.project().map(|(id, _)| id.clone()),
        }),
    });
    let upload_directory = Signal::derive(move || {
        if let Some(directory) = directory.get() {
            return Some(directory.path);
        }
        let Some(Ok(profile)) = active_profile_resource.get() else {
            return None;
        };
        if profile
            .is_some_and(|profile| profile.file_filter() == ProfileFileFilter::ProfileProjects)
        {
            return None;
        }
        listing.get().and_then(|(request, result)| {
            (request.generation == listing_generation.get()
                && request.show_hidden_files == files_state.show_hidden_files()
                && request.target == DirectoryTarget::Home)
                .then(|| result.ok().map(|listing| listing.path.clone()))
                .flatten()
        })
    });
    let controls_disabled = Signal::derive(move || !profile_fetch_state.get().is_ready());
    let search_active = Signal::derive(move || {
        files_state.normalized_query().is_some()
            || file_search::normalized_absolute_submission(&files_state.query().get()).is_some()
    });
    let loading = Memo::new(move |_| {
        if profile_fetch_state.get() == ProfileFetchState::Loading
            || files_state.server_search_fetching().get()
        {
            return true;
        }
        if !profile_fetch_state.get().is_ready() {
            return false;
        }
        let profile_scope_pending = profile_file_scope.get().is_none();
        let project_roots = current_directory.get().is_none()
            && active_profile_resource.with(|result| {
                matches!(result, Some(Ok(Some(profile))) if profile.file_filter() == ProfileFileFilter::ProfileProjects)
            });
        if project_roots {
            return profile_scope_pending || profile_scope_fetching.get() || file_fetching.get();
        }
        let listing_pending = match listing.get() {
            Some((request, _)) => {
                request.generation != listing_generation.get()
                    || request.show_hidden_files != files_state.show_hidden_files()
                    || request.target
                        != files_state.directory_target(
                            current_directory.get().unwrap_or(DirectoryTarget::Home),
                        )
            }
            None => true,
        };
        profile_scope_pending
            || listing_pending
            || listing_fetching.get()
            || profile_scope_fetching.get()
            || file_fetching.get()
            || files_state.directory_pages().with(|cache| {
                cache.is_loading(&list_directory::ListDirectory {
                    show_hidden_files: files_state.show_hidden_files(),
                    target: files_state
                        .directory_target(current_directory.get().unwrap_or(DirectoryTarget::Home)),
                    generation: listing_generation.get(),
                })
            })
    });
    let loading = Signal::derive(move || {
        current_directory.get();
        listing_generation.get();
        files_state.query().get();
        files_state.viewing().get();
        loading.get()
    });

    view! {
        <div
            class="flex h-full w-full items-center gap-1"
            class:invisible=move || search.is_open()
            inert=move || search.is_open()
        >
            {on_back
                .map(|on_click| {
                    view! {
                        <HeaderIconButton
                            aria_label=t_string!(i18n, workspace.overview)
                            test_id=test_ids::TERMINAL_TAB_BUTTON.value()
                            on_click
                        >
                            <LucideIcon icon=icondata::LuArrowLeft size=20 />
                        </HeaderIconButton>
                    }
                })}
            <crate::shared::ui::page_title::PageTitle
                test_id=test_ids::FILES_TITLE.value()
                title=Signal::derive(move || {
                    directory
                        .get()
                        .map_or_else(
                            || t_string!(i18n, files.title).to_owned(),
                            |directory| directory.title,
                        )
                })
                help=Some(PageTitleHelp {
                    label: t_string!(i18n, files.about).into(),
                    text: Signal::derive(move || t_string!(i18n, files.help).to_owned()),
                })
                icon=Some(
                    ViewFn::from(move || {
                        directory
                            .get()
                            .and_then(|directory| directory.project_id)
                            .map(|project_id| view! { <ProjectRootMark project_id /> })
                    }),
                )
            />
            <Show when=move || upload_directory.get().is_some()>
                <FilesAppBarAction>
                    <super::files_upload_menu::FilesUploadMenu current_directory=upload_directory />
                </FilesAppBarAction>
            </Show>
            <FilesAppBarAction>
                <Show when=move || profile_fetch_state.get().is_ready()>
                    <FilesOptionsMenu disabled=controls_disabled />
                </Show>
            </FilesAppBarAction>
            <FilesAppBarAction>
                <SearchInputTrigger
                    controller=search
                    test_id=test_ids::FILES_SEARCH_BUTTON.value()
                    aria_label=t_string!(i18n, files.search)
                    active_aria_label=t_string!(i18n, files.edit_search)
                    active=search_active
                    disabled=controls_disabled
                />
            </FilesAppBarAction>
        </div>
        <LoadingPing
            active=loading
            label=t_string!(i18n, files.loading)
            test_id=test_ids::FILES_LOADING_PING.value()
            class="files-app-bar-loading"
        />
    }
}

#[component]
fn FilesAppBarAction(
    children: Children,
    #[prop(optional, into)] absent: Signal<bool>,
) -> impl IntoView {
    view! {
        <div class="files-app-bar-action" attr:aria-hidden=move || absent.get().then_some("true")>
            {children()}
        </div>
    }
}

#[component]
fn FilesSearchForm(search: SearchInputController) -> impl IntoView {
    let navigation = expect_context::<FilesRouteContext>();
    let i18n = use_i18n();
    let files_state = expect_context::<FilesViewState>();
    let listing_generation = files_state.listing_generation();
    let query = files_state.query();
    let submitting = RwSignal::new(false);
    let active_profile_query = use_get_active_profile();
    let submit_absolute_path = Callback::new(move |path: String| {
        submitting.set(true);
        let generation = listing_generation.get_untracked();
        let profile_at_submission = active_profile_query.get_untracked().and_then(Result::ok);
        let profile_filter_at_submission =
            active_profile_file_filter(profile_at_submission.as_ref().and_then(Option::as_ref));
        let lookup = list_directory::list_directory(list_directory::ListDirectory {
            show_hidden_files: files_state.show_hidden_files(),
            target: files_state.directory_target(DirectoryTarget::AbsolutePath(path.clone())),
            generation,
        });
        spawn_local(async move {
            let result = lookup.await;
            if submitting.try_get_untracked().is_none()
                || listing_generation.get_untracked() != generation
            {
                let _ = submitting.try_set(false);
                return;
            }

            let profile_current = active_profile_query
                .try_get_untracked()
                .flatten()
                .and_then(Result::ok);
            if active_profile_file_filter(profile_current.as_ref().and_then(Option::as_ref))
                != profile_filter_at_submission
            {
                let _ = submitting.try_set(false);
                return;
            }

            let _ = submitting.try_set(false);
            match result {
                Ok(listing) => {
                    navigation.open_directory(listing.path.clone(), None);
                }
                Err(_) => {
                    files_state.open_file(path);
                }
            }
        });
    });
    Effect::new(move |_| {
        listing_generation.get();
        submitting.set(false);
    });
    let submit_search = Callback::new(move |query: String| {
        if let Some(path) = file_search::normalized_absolute_submission(&query) {
            submit_absolute_path.run(path);
        }
    });

    view! {
        <SearchInput
            controller=search
            query
            input_test_id=test_ids::FILES_SEARCH_INPUT.value()
            close_test_id=test_ids::FILES_SEARCH_CLOSE.value()
            aria_label=t_string!(i18n, files.search_label)
            placeholder=t_string!(i18n, files.search_placeholder)
            close_aria_label=t_string!(i18n, files.close_search)
            submitting
            max_length=FILE_SEARCH_QUERY_CHARACTERS_MAX
            on_submit=submit_search
            input_size=TextInputSize::Compact
            dismiss_on_blur=true
            on_clear=Callback::new(move |()| files_state.clear_search())
            trailing=Box::new(move || {
                if file_search::is_absolute_query(&query.get()) {
                    view! {
                        <span class="files-search-path-hint">
                            {move || t_string!(i18n, files.enter_to_open_path)}
                        </span>
                    }
                        .into_any()
                } else {
                    view! { <FileSearchModeButton /> }.into_any()
                }
            })
        />
    }
}

#[component]
fn FileSearchModeButton() -> impl IntoView {
    let i18n = use_i18n();
    let files_state = expect_context::<FilesViewState>();
    let recursive = move || files_state.search_mode() == FileSearchMode::Recursive;

    let label = Signal::derive(move || {
        if recursive() {
            t_string!(i18n, files.search_mode_folder_action).to_owned()
        } else {
            t_string!(i18n, files.search_mode_recursive_action).to_owned()
        }
    });

    view! {
        <span
            class="contents"
            title=move || {
                if recursive() {
                    t_string!(i18n, files.search_mode_recursive).to_owned()
                } else {
                    t_string!(i18n, files.search_mode_folder).to_owned()
                }
            }
        >
            <HeaderIconButton
                test_id=test_ids::FILES_SEARCH_MODE.value()
                aria_label=label
                aria_pressed=Signal::derive(recursive)
                preserve_focus=true
                on_click=Callback::new(move |()| {
                    files_state
                        .set_search_mode(
                            if recursive() {
                                FileSearchMode::Folder
                            } else {
                                FileSearchMode::Recursive
                            },
                        );
                })
            >
                {move || {
                    view! {
                        <LucideIcon
                            icon=if recursive() {
                                icondata::LuFolderTree
                            } else {
                                icondata::LuFolder
                            }
                            size=20
                        />
                    }
                }}
            </HeaderIconButton>
        </span>
    }
}
