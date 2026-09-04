//! Files app-bar profile state and interaction controls.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{FILE_SEARCH_QUERY_CHARACTERS_MAX, ProjectId};
use mimux_ui_contracts::test_ids;

use crate::{
    entities::profiles::api::query::use_get_active_profile,
    shared::ui::{
        app_bar::AppBar,
        header_icon_button::HeaderIconButton,
        icon_tile::IconTile,
        lucide_icon::LucideIcon,
        search_input::{
            SearchInput, SearchInputController, SearchInputTrigger, use_search_input_with_open,
        },
        text_input::TextInputSize,
    },
    views::files::{
        api::{
            file_search,
            get_profile_file_scope::{ProfileFileScope, use_active_profile_file_scope},
            get_upload_file_constraints,
            list_directory::{self, DirectoryListing, DirectoryTarget},
        },
        files_view_state::{FileSearchMode, FilesViewState, active_profile_file_filter},
        ui::{
            files_options_menu::FilesOptionsMenu, project_root_mark::ProjectRootMark,
            upload_file_action::UploadFileAction,
        },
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

fn directory_name(path: &str) -> String {
    path.rsplit('/')
        .find(|segment| !segment.is_empty())
        .unwrap_or("/")
        .to_string()
}

#[component]
pub(in crate::views::files) fn FilesAppBar(
    profile_fetch_state: RwSignal<ProfileFetchState>,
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
                <FilesAppBarContent profile_fetch_state search />

                <Show when=profiles_ready>
                    <FilesSearchForm search />
                </Show>
            </div>
        </AppBar>
    }
}

#[component]
fn FilesAppBarContent(
    profile_fetch_state: RwSignal<ProfileFetchState>,
    search: SearchInputController,
) -> impl IntoView {
    let i18n = use_i18n();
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
    let directory = Memo::new(move |_| {
        if !profile_fetch_state.get().is_ready() {
            return None;
        }

        match (profile_file_scope.get(), listing.get()) {
            (Some(Some(Ok(ProfileFileScope::ProjectDirectories { .. }))), _)
                if current_directory.get().is_none() =>
            {
                None
            }
            (Some(scope), Some((generation, Ok(DirectoryListing { path, .. }))))
                if generation == listing_generation.get() =>
            {
                let target = current_directory.get().unwrap_or(DirectoryTarget::Home);
                let filter_root = match target {
                    DirectoryTarget::Project { project_id, .. } => scope
                        .as_ref()
                        .and_then(|result| result.as_ref().ok())
                        .and_then(|scope| scope.root_for_project_path(&project_id, &path)),
                    DirectoryTarget::Home | DirectoryTarget::AbsolutePath(_) => None,
                };
                let title = filter_root.as_ref().map_or_else(
                    || directory_name(&path),
                    |filter_root| directory_name(&filter_root.path),
                );
                let project_id = filter_root.map(|filter_root| filter_root.project_id);
                Some(FilesAppBarDirectory {
                    path,
                    title,
                    project_id,
                })
            }
            _ => None,
        }
    });
    let upload_constraints = get_upload_file_constraints::use_upload_file_constraints();
    let controls_disabled = Signal::derive(move || !profile_fetch_state.get().is_ready());
    let search_active = Signal::derive(move || {
        files_state.normalized_query().is_some()
            || file_search::normalized_absolute_submission(&files_state.query().get()).is_some()
    });
    let loading = Signal::derive(move || {
        if profile_fetch_state.get() == ProfileFetchState::Loading
            || files_state.recursive_search_pending().get()
        {
            return true;
        }
        if !profile_fetch_state.get().is_ready() {
            return false;
        }
        let profile_scope_pending = profile_file_scope.get().is_none();
        let listing_pending = match listing.get() {
            Some((generation, _)) => generation != listing_generation.get(),
            None => true,
        };
        profile_scope_pending || listing_pending
    });

    view! {
        <div
            class="flex h-full w-full items-center gap-1"
            class:invisible=move || search.is_open()
            inert=move || search.is_open()
        >
            <div class="flex min-w-0 flex-1 items-center gap-2.5">
                {move || {
                    directory
                        .get()
                        .and_then(|directory| directory.project_id)
                        .map_or_else(
                            || {
                                view! {
                                    <IconTile>
                                        <LucideIcon icon=icondata::LuFolder size=20 />
                                    </IconTile>
                                }
                                    .into_any()
                            },
                            |project_id| { view! { <ProjectRootMark project_id /> }.into_any() },
                        )
                }}
                <h1
                    data-testid=test_ids::FILES_TITLE.value()
                    class="min-w-0 flex-1 truncate text-xl font-bold tracking-tight"
                >
                    {move || {
                        directory
                            .get()
                            .map_or_else(
                                || t_string!(i18n, files.title).to_owned(),
                                |directory| directory.title,
                            )
                    }}
                </h1>
            </div>
            {
                let directory = Signal::derive(move || {
                    directory.get().map(|directory| directory.path)
                });
                let absent = Signal::derive(move || directory.get().is_none());
                view! {
                    <FilesAppBarAction absent>
                        <UploadFileAction directory constraints=upload_constraints />
                    </FilesAppBarAction>
                }
            }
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
        <Show when=move || loading.get()>
            <FilesLoadingPing />
        </Show>
    }
}

#[component]
fn FilesAppBarAction(
    children: Children,
    #[prop(optional, into)] absent: Signal<bool>,
) -> impl IntoView {
    view! {
        <div
            class="h-11 flex-none"
            class:w-0=move || absent.get()
            class:w-11=move || !absent.get()
            class:pointer-events-none=move || absent.get()
            attr:aria-hidden=move || absent.get().then_some("true")
        >
            {children()}
        </div>
    }
}

#[component]
fn FilesLoadingPing() -> impl IntoView {
    view! {
        <span
            data-testid=test_ids::FILES_LOADING_PING.value()
            class="pointer-events-none absolute -bottom-3 left-1/2 z-(--z-content-overlay) flex size-2.5 -translate-x-1/2"
            aria-hidden="true"
        >
            <span class="absolute inline-flex size-full rounded-full bg-accent opacity-60 motion-safe:animate-ping motion-reduce:animate-none"></span>
            <span class="relative inline-flex size-2.5 rounded-full bg-accent"></span>
        </span>
    }
}

#[component]
fn FilesSearchForm(search: SearchInputController) -> impl IntoView {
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
        let lookup = list_directory::list_directory(path.clone());
        spawn_local(async move {
            let result = lookup.await;
            if listing_generation.get_untracked() != generation {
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
                Ok(DirectoryListing { path, .. }) => {
                    files_state.navigate(Some(DirectoryTarget::AbsolutePath(path)));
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
                        <span class="max-w-20 flex-none text-center text-micro leading-tight text-faint">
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
