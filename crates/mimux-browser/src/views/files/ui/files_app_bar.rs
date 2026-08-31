//! Files app-bar profile state and interaction controls.

use leptos::{html, leptos_dom::helpers::request_animation_frame, prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::ProjectId;
use mimux_ui_contracts::test_ids;

use crate::{
    entities::profiles::api::query::use_get_active_profile,
    shared::ui::{
        app_bar::AppBar,
        header_icon_button::HeaderIconButton,
        icon_tile::IconTile,
        loading_bar::LoadingBar,
        lucide_icon::LucideIcon,
        text_input::{TextInput, TextInputType},
    },
    views::files::{
        api::{
            file_search,
            get_profile_file_scope::{ProfileFileScope, use_active_profile_file_scope},
            get_upload_file_constraints,
            list_directory::{self, DirectoryListing, DirectoryTarget},
        },
        files_view_state::{FilesViewState, active_profile_file_filter},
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

fn schedule_search_focus(search_open: RwSignal<bool>, search_input: NodeRef<html::Input>) {
    request_animation_frame(move || {
        if search_open.get_untracked()
            && let Some(input) = search_input.get()
        {
            let _ = input.focus();
        }
    });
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
    let search_open = RwSignal::new(false);
    let search_input = NodeRef::<html::Input>::new();
    let search_button = NodeRef::<html::Button>::new();

    Effect::new(move |_| {
        if !profiles_ready() {
            search_open.set(false);
            return;
        }
        if !search_open.get() {
            return;
        }
        schedule_search_focus(search_open, search_input);
    });

    view! {
        <AppBar title=t_string!(i18n, files.title) title_visually_hidden=true>
            <div class="relative h-11 w-full">
                <FilesAppBarContent profile_fetch_state search_open search_button />

                <Show when=profiles_ready>
                    <FilesSearchForm search_open search_input search_button />
                </Show>
            </div>
        </AppBar>
        <Show when=move || profile_fetch_state.get() == ProfileFetchState::Loading>
            <LoadingBar />
        </Show>
    }
}

#[component]
fn FilesAppBarContent(
    profile_fetch_state: RwSignal<ProfileFetchState>,
    search_open: RwSignal<bool>,
    search_button: NodeRef<html::Button>,
) -> impl IntoView {
    let i18n = use_i18n();
    let files_state = expect_context::<FilesViewState>();
    let current_directory = files_state.current_directory();
    let listing_generation = files_state.listing_generation();
    let active_profile_resource = use_get_active_profile();
    let profile_file_scope =
        use_active_profile_file_scope(active_profile_resource, listing_generation);
    let listing = list_directory::use_list_directory(move || list_directory::ListDirectory {
        target: current_directory
            .get()
            .map_or(DirectoryTarget::Home, DirectoryTarget::AbsolutePath),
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
                let filter_root = scope
                    .as_ref()
                    .and_then(|result| result.as_ref().ok())
                    .and_then(|scope| scope.root_for_path(&path));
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
    let controls_disabled =
        Signal::derive(move || !profile_fetch_state.get().is_ready() || search_open.get());
    let open_search = Callback::new(move |()| {
        if profile_fetch_state.get_untracked().is_ready() {
            search_open.set(true);
        }
    });

    view! {
        <div
            class="flex h-full w-full items-center gap-1"
            class:pointer-events-none=move || search_open.get()
            attr:aria-hidden=move || search_open.get().then_some("true")
            inert=move || search_open.get()
        >
            <div
                class="flex min-w-0 flex-1 origin-left items-center gap-2.5 motion-safe:transition-[opacity,scale] motion-safe:duration-200 motion-safe:ease-out"
                class:opacity-0=move || search_open.get()
                class:opacity-100=move || !search_open.get()
                class:scale-95=move || search_open.get()
                class:scale-100=move || !search_open.get()
            >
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
                    <FilesAppBarAction minimized=search_open absent>
                        <UploadFileAction directory constraints=upload_constraints />
                    </FilesAppBarAction>
                }
            }
            <FilesAppBarAction minimized=search_open>
                <Show when=move || profile_fetch_state.get().is_ready()>
                    <FilesOptionsMenu disabled=controls_disabled />
                </Show>
            </FilesAppBarAction>
            <FilesAppBarAction minimized=search_open>
                <HeaderIconButton
                    node_ref=search_button
                    test_id=test_ids::FILES_SEARCH_BUTTON.value()
                    aria_label=t_string!(i18n, files.search)
                    disabled=controls_disabled
                    on_click=open_search
                >
                    <LucideIcon icon=icondata::LuSearch size=22 />
                </HeaderIconButton>
            </FilesAppBarAction>
        </div>
    }
}

#[component]
fn FilesAppBarAction(
    children: Children,
    minimized: RwSignal<bool>,
    #[prop(optional, into)] absent: Signal<bool>,
) -> impl IntoView {
    let hidden = Signal::derive(move || minimized.get() || absent.get());

    view! {
        <div
            class="h-11 flex-none origin-center motion-safe:transition-[opacity,scale] motion-safe:duration-200 motion-safe:ease-out"
            class:w-0=move || absent.get()
            class:w-11=move || !absent.get()
            class:opacity-0=move || hidden.get()
            class:opacity-100=move || !hidden.get()
            class:scale-0=move || hidden.get()
            class:scale-100=move || !hidden.get()
            class:pointer-events-none=move || hidden.get()
            attr:aria-hidden=move || hidden.get().then_some("true")
        >
            {children()}
        </div>
    }
}

#[component]
fn FilesSearchForm(
    search_open: RwSignal<bool>,
    search_input: NodeRef<html::Input>,
    search_button: NodeRef<html::Button>,
) -> impl IntoView {
    let i18n = use_i18n();
    let files_state = expect_context::<FilesViewState>();
    let current_directory = files_state.current_directory();
    let listing_generation = files_state.listing_generation();
    let query = files_state.query();
    let viewing = files_state.viewing();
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

            let _ = query.try_set(String::new());
            let _ = search_open.try_set(false);
            let _ = submitting.try_set(false);
            match result {
                Ok(DirectoryListing { path, .. }) => {
                    viewing.set(None);
                    current_directory.set(Some(path));
                }
                Err(_) => {
                    let _ = viewing.try_set(Some(path));
                }
            }
        });
    });
    Effect::new(move |_| {
        listing_generation.get();
        query.set(String::new());
        search_open.set(false);
        submitting.set(false);
    });
    let input_disabled = Signal::derive(move || !search_open.get() || submitting.get());
    let close_search = Callback::new(move |()| {
        query.set(String::new());
        search_open.set(false);
        request_animation_frame(move || {
            if let Some(button) = search_button.get() {
                let _ = button.focus();
            }
        });
    });

    view! {
        <form
            class="absolute inset-0 z-(--z-content-overlay) flex min-w-0 origin-right items-center gap-1.5 motion-safe:transition-[opacity,scale] motion-safe:duration-200 motion-safe:ease-out"
            class:pointer-events-none=move || !search_open.get()
            class:pointer-events-auto=move || search_open.get()
            class:opacity-0=move || !search_open.get()
            class:opacity-100=move || search_open.get()
            class:scale-95=move || !search_open.get()
            class:scale-100=move || search_open.get()
            attr:aria-hidden=move || (!search_open.get()).then_some("true")
            inert=move || !search_open.get()
            on:submit=move |event| {
                event.prevent_default();
                if !search_open.get_untracked() || submitting.get_untracked() {
                    return;
                }
                let Some(path) = file_search::normalized_absolute_submission(&query.get_untracked())
                else {
                    return;
                };
                submit_absolute_path.run(path);
            }
        >
            <label class="flex-1 min-w-0">
                <span class="sr-only">{move || t_string!(i18n, files.search_label)}</span>
                <TextInput
                    node_ref=search_input
                    test_id=test_ids::FILES_SEARCH_INPUT.value()
                    aria_label=t_string!(i18n, files.search_label)
                    placeholder=t_string!(i18n, files.search_placeholder)
                    input_type=TextInputType::Search
                    disabled=input_disabled
                    value=query
                />
            </label>
            {move || {
                file_search::is_absolute_query(&query.get())
                    .then(|| {
                        view! {
                            <span class="max-w-20 flex-none text-center text-micro leading-tight text-faint">
                                {move || t_string!(i18n, files.enter_to_open_path)}
                            </span>
                        }
                    })
            }}
            <HeaderIconButton
                test_id=test_ids::FILES_SEARCH_CLOSE.value()
                aria_label=t_string!(i18n, files.close_search)
                disabled=input_disabled
                on_click=close_search
            >
                <LucideIcon icon=icondata::LuX size=21 />
            </HeaderIconButton>
        </form>
    }
}
