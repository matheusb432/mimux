//! Files directory listing, navigation, and presentation.

use leptos::{html, prelude::*, task::spawn_local};
use mimux_models::SessionName;
use mimux_ui_contracts::test_ids;
use mimux_wire::{FileAccessRootDto, FileEntryDto, FileEntryKindDto, FileListingV2Dto};

use super::{
    super::{FilesViewState, active_file_access_scope, api},
    FilesOptionsMenu,
};
use crate::{
    app::use_app_navigation,
    entities::profiles::{ProjectAppearanceMark, use_get_profiles, use_list_projects},
    shared::ui::{
        AppBar, Button, ButtonSize, ButtonVariant, Chevron, Eyebrow, HeaderIconButton, IconButton,
        IconButtonTone, IconTile, IconTileTone, ListItemText, ListItemTextPresentation, ListRow,
        LucideIcon, NoticePanel, Screen, ScreenBody, ScreenBodyPresentation, StatusState,
        StatusStateVariant, TextInput, TextInputType,
    },
};

#[derive(Clone)]
struct DirectoryChrome {
    title: String,
    project: Option<SessionName>,
    back_destination: Option<DirectoryBackDestination>,
}

#[derive(Clone)]
enum DirectoryBackDestination {
    ProfileRoot,
    Directory(String),
}

#[component]
pub(in crate::views::files) fn FileBrowser(viewing: RwSignal<Option<String>>) -> impl IntoView {
    let files_state = expect_context::<FilesViewState>();
    let current_directory = files_state.current_directory();
    let listing_generation = files_state.listing_generation();
    let search_open = RwSignal::new(false);
    let query = RwSignal::new(String::new());
    let submitting = RwSignal::new(false);
    let directory_chrome = RwSignal::new(None::<DirectoryChrome>);
    let profiles_query = use_get_profiles();
    let listing = api::use_list_directory(move || api::GetFileListing {
        path: current_directory.get(),
        generation: listing_generation.get(),
    });
    let submit_absolute_path = Callback::new(move |path: String| {
        submitting.set(true);
        let generation = listing_generation.get_untracked();
        let profiles = profiles_query.get_untracked().and_then(Result::ok);
        let access_scope = active_file_access_scope(profiles.as_ref());
        let lookup = api::list_directory(path.clone());
        spawn_local(async move {
            let result = lookup.await;
            if listing_generation.get_untracked() != generation {
                return;
            }

            let profiles = profiles_query
                .try_get_untracked()
                .flatten()
                .and_then(Result::ok);
            if active_file_access_scope(profiles.as_ref()) != access_scope {
                let _ = submitting.try_set(false);
                return;
            }

            let _ = query.try_set(String::new());
            let _ = search_open.try_set(false);
            let _ = submitting.try_set(false);
            match result {
                Ok(FileListingV2Dto::Directory { path, .. }) => {
                    current_directory.set(Some(path));
                }
                Ok(FileListingV2Dto::ProfileRoot { .. }) => {
                    current_directory.set(None);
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
    synchronize_directory_chrome(listing, listing_generation, directory_chrome);

    view! {
        <Screen>
            <FilesAppBar
                search_open=search_open
                query=query
                submitting=submitting
                directory_chrome=directory_chrome
                submit_absolute_path=submit_absolute_path
            />
            <FileBrowserBody
                listing=listing
                listing_generation=listing_generation
                current_directory=current_directory
                query=query
                viewing=viewing
            />
        </Screen>
    }
}

fn synchronize_directory_chrome(
    listing: api::FileListingResource,
    listing_generation: RwSignal<u64>,
    directory_chrome: RwSignal<Option<DirectoryChrome>>,
) {
    Effect::new(move |_| {
        let chrome = match listing.get() {
            Some((
                generation,
                Ok(FileListingV2Dto::Directory {
                    path, parent, root, ..
                }),
            )) if generation == listing_generation.get() => {
                let title = root.as_ref().map_or_else(
                    || {
                        path.rsplit('/')
                            .find(|segment| !segment.is_empty())
                            .unwrap_or("/")
                            .to_string()
                    },
                    |root| root.label.clone(),
                );
                let back_destination = parent.map_or_else(
                    || root.as_ref().map(|_| DirectoryBackDestination::ProfileRoot),
                    |parent| Some(DirectoryBackDestination::Directory(parent)),
                );
                let project = project_session_name(root.and_then(|root| root.project_session_name));
                Some(DirectoryChrome {
                    title,
                    project,
                    back_destination,
                })
            }
            _ => None,
        };
        directory_chrome.set(chrome);
    });
}

#[component]
fn FileBrowserBody(
    listing: api::FileListingResource,
    listing_generation: RwSignal<u64>,
    current_directory: RwSignal<Option<String>>,
    query: RwSignal<String>,
    viewing: RwSignal<Option<String>>,
) -> impl IntoView {
    view! {
        <ScreenBody presentation=ScreenBodyPresentation::Files>
            <Transition fallback=move || {
                view! { <StatusState message="loading..." variant=StatusStateVariant::Loading /> }
            }>
                {move || match listing.get() {
                    Some((generation, Err(_))) if generation == listing_generation.get() => {
                        let action = Box::new(move || {
                            view! {
                                <Button
                                    variant=ButtonVariant::AccentSubtle
                                    size=ButtonSize::Compact
                                    on_click=Callback::new(move |()| current_directory.set(None))
                                >
                                    "go home"
                                </Button>
                            }
                                .into_any()
                        }) as Children;
                        view! {
                            <StatusState
                                message="couldn't load directory"
                                action=Some(action)
                                variant=StatusStateVariant::Error
                            />
                        }
                            .into_any()
                    }
                    Some(
                        (generation, Ok(FileListingV2Dto::ProfileRoot { roots })),
                    ) if generation == listing_generation.get() => {
                        view! { <ProfileRootRows roots /> }.into_any()
                    }
                    Some(
                        (
                            generation,
                            Ok(FileListingV2Dto::Directory { path, parent: _, root, entries }),
                        ),
                    ) if generation == listing_generation.get() => {
                        view! {
                            <DirectoryRows
                                path=path
                                root=root
                                entries=entries
                                query=query
                                viewing=viewing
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
fn ProfileRootRows(roots: Vec<FileAccessRootDto>) -> impl IntoView {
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
                        "Open Settings"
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
                                    message="loading..."
                                    action=Some(open_settings_action())
                                    variant=StatusStateVariant::Loading
                                />
                            }
                                .into_any()
                        }
                        Some(Err(error)) => {
                            view! {
                                <StatusState
                                    message=error.to_string()
                                    action=Some(open_settings_action())
                                    variant=StatusStateVariant::Error
                                />
                            }
                                .into_any()
                        }
                        Some(Ok(profiles)) => {
                            let (message, detail) = if profiles.active_profile().is_some() {
                                (
                                    "No project folders in the active profile.",
                                    Some("Add tracked projects in Settings."),
                                )
                            } else {
                                (
                                    "No active profile. Choose one in Settings to browse project folders.",
                                    None,
                                )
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
                                            "Open Settings"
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
            <Eyebrow>"Project folders"</Eyebrow>
            <For each=move || roots_for_rows.clone() key=|root| root.path.clone() let:root>
                {
                    let path = root.path.clone();
                    let project = project_session_name(root.project_session_name);
                    let label = root.label.clone();
                    let detail = root.path.clone();
                    let file_name = root.label.clone();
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

fn project_session_name(project: Option<String>) -> Option<SessionName> {
    project.and_then(|project| SessionName::try_new(project).ok())
}

#[component]
fn ProjectRootMark(project: Option<SessionName>) -> impl IntoView {
    let profiles_query = use_get_profiles();
    let projects_query = use_list_projects();

    view! {
        {move || {
            profiles_query
                .get()
                .and_then(Result::ok)
                .and_then(|profiles| {
                    let profile = profiles.active_profile()?;
                    let project_session_name = project.as_ref()?;
                    let projects = projects_query.get().and_then(Result::ok)?;
                    let project_id = projects
                        .iter()
                        .find(|project| {
                            project.mux_session_name().as_ref() == project_session_name.as_ref()
                        })?
                        .id();
                    profile
                        .projects()
                        .iter()
                        .find(|profile_project| profile_project.id() == project_id)
                        .map(|profile_project| profile_project.appearance().clone())
                })
                .map_or_else(
                    || {
                        view! {
                            <IconTile>
                                <LucideIcon icon=icondata::LuFolderGit2 size=20 />
                            </IconTile>
                        }
                            .into_any()
                    },
                    |appearance| {
                        view! { <ProjectAppearanceMark appearance=appearance size=20 /> }.into_any()
                    },
                )
        }}
    }
}

#[component]
fn DirectoryRows(
    path: String,
    root: Option<FileAccessRootDto>,
    entries: Vec<FileEntryDto>,
    query: RwSignal<String>,
    viewing: RwSignal<Option<String>>,
) -> impl IntoView {
    let dir = path.clone();
    let entries_for_rows = entries.clone();
    let unix_time_seconds_current = unix_time_seconds();

    view! {
        <Breadcrumbs path=path root=root />
        {entries
            .is_empty()
            .then(|| {
                view! {
                    <StatusState message="empty directory" variant=StatusStateVariant::Empty />
                }
            })}
        <For
            each=move || {
                let query = query.get();
                if query.is_empty() || api::is_absolute_query(&query) {
                    entries_for_rows.clone()
                } else {
                    api::ranked_entry_indices(&query, &entries_for_rows)
                        .into_iter()
                        .map(|index| entries_for_rows[index].clone())
                        .collect()
                }
            }
            key=|entry| entry.name.clone()
            let:entry
        >
            <EntryRow entry=entry dir=dir.clone() now=unix_time_seconds_current viewing=viewing />
        </For>
    }
}

#[component]
fn Breadcrumbs(path: String, root: Option<FileAccessRootDto>) -> impl IntoView {
    let current_directory = expect_context::<FilesViewState>().current_directory();
    let profiles_query = use_get_profiles();
    let has_root = root.is_some();
    let profile_label = Signal::derive(move || {
        has_root
            .then(|| profiles_query.get().and_then(Result::ok))
            .flatten()
            .and_then(|profiles| {
                profiles
                    .active_profile_name()
                    .map(|profile_name| profile_name.as_str().to_string())
            })
    });
    let segments = breadcrumb_entries(&path, root.as_ref());
    let current = segments.len().saturating_sub(1);

    view! {
        <div class="flex min-h-11 items-center gap-2 overflow-x-auto whitespace-nowrap border-b border-line font-mono text-[11.5px] [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
            {move || {
                profile_label
                    .get()
                    .map(|label| {
                        view! {
                            <button
                                data-testid=test_ids::FILES_BREADCRUMB.value()
                                class="min-h-11 shrink-0 rounded border-0 bg-transparent px-0 py-2 text-dim [font:inherit] cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                                on:click=move |_| current_directory.set(None)
                            >
                                {label}
                            </button>
                        }
                    })
            }}
            {segments
                .into_iter()
                .enumerate()
                .map(|(i, (label, full))| {
                    view! {
                        {move || {
                            (i > 0 || profile_label.get().is_some())
                                .then(|| {
                                    view! {
                                        <span class="shrink-0 text-faint" aria-hidden="true">
                                            "/"
                                        </span>
                                    }
                                })
                        }}
                        <button
                            data-testid=test_ids::FILES_BREADCRUMB.value()
                            class="min-h-11 shrink-0 bg-transparent border-0 [font:inherit] cursor-pointer py-2 px-0 max-w-[44vw] overflow-hidden text-ellipsis whitespace-nowrap rounded focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                            class:text-accent=i == current
                            class:text-dim=i != current
                            aria-current=(i == current).then_some("page")
                            on:click=move |_| current_directory.set(Some(full.clone()))
                        >
                            {label}
                        </button>
                    }
                })
                .collect_view()}
        </div>
    }
}

#[component]
fn FilesAppBar(
    search_open: RwSignal<bool>,
    query: RwSignal<String>,
    submitting: RwSignal<bool>,
    directory_chrome: RwSignal<Option<DirectoryChrome>>,
    submit_absolute_path: Callback<String>,
) -> impl IntoView {
    let files_state = expect_context::<FilesViewState>();
    let current_directory = files_state.current_directory();
    let search_input = NodeRef::<html::Input>::new();

    Effect::new(move |_| {
        if search_open.get()
            && let Some(input) = search_input.get()
        {
            let _ = input.focus();
        }
    });

    view! {
        <AppBar title="Files" title_visually_hidden=true>
            {move || {
                if search_open.get() {
                    view! {
                        <form
                            class="flex-1 min-w-0 flex items-center gap-1.5 origin-right motion-safe:animate-entry-scale"
                            on:submit=move |event| {
                                event.prevent_default();
                                if submitting.get_untracked() {
                                    return;
                                }
                                let Some(path) = api::normalized_absolute_submission(
                                    &query.get_untracked(),
                                ) else {
                                    return;
                                };
                                submit_absolute_path.run(path);
                            }
                        >
                            <label class="flex-1 min-w-0">
                                <span class="sr-only">"File name or absolute path"</span>
                                <TextInput
                                    node_ref=search_input
                                    test_id=test_ids::FILES_SEARCH_INPUT.value()
                                    aria_label="File name or absolute path"
                                    placeholder="File name or /absolute/path"
                                    input_type=TextInputType::Search
                                    autofocus=true
                                    disabled=Signal::derive(move || submitting.get())
                                    value=query
                                />
                            </label>
                            {move || {
                                api::is_absolute_query(&query.get())
                                    .then(|| {
                                        view! {
                                            <span class="max-w-20 flex-none text-center text-[9.5px] leading-tight text-faint">
                                                "Enter to open path"
                                            </span>
                                        }
                                    })
                            }}
                            <HeaderIconButton
                                test_id=test_ids::FILES_SEARCH_CLOSE.value()
                                aria_label="Close file search"
                                disabled=move || submitting.get()
                                on_click=Callback::new(move |()| {
                                    query.set(String::new());
                                    search_open.set(false);
                                })
                            >
                                <LucideIcon icon=icondata::LuX size=21 />
                            </HeaderIconButton>
                        </form>
                    }
                        .into_any()
                } else {
                    view! {
                        <div class="flex w-full items-center gap-1">
                            {move || {
                                directory_chrome
                                    .get()
                                    .and_then(|chrome| {
                                        chrome
                                            .back_destination
                                            .map(|destination| {
                                                view! {
                                                    <div class="-ml-2 shrink-0">
                                                        <IconButton
                                                            test_id=test_ids::APP_BAR_NAVIGATION.value()
                                                            tone=IconButtonTone::Accent
                                                            aria_label="Back to parent folder"
                                                            on_click=Callback::new(move |()| {
                                                                match &destination {
                                                                    DirectoryBackDestination::ProfileRoot => {
                                                                        current_directory.set(None);
                                                                    }
                                                                    DirectoryBackDestination::Directory(path) => {
                                                                        current_directory.set(Some(path.clone()));
                                                                    }
                                                                }
                                                            })
                                                        >
                                                            <LucideIcon icon=icondata::LuArrowLeft size=22 />
                                                        </IconButton>
                                                    </div>
                                                }
                                            })
                                    })
                            }}
                            <div class="flex min-w-0 flex-1 items-center gap-2.5">
                                {move || {
                                    directory_chrome
                                        .get()
                                        .and_then(|chrome| chrome.project)
                                        .map(|project| {
                                            view! { <ProjectRootMark project=Some(project) /> }
                                        })
                                }}
                                <h1
                                    data-testid=test_ids::FILES_TITLE.value()
                                    class="min-w-0 flex-1 truncate text-[19px] font-bold tracking-[-0.02em]"
                                >
                                    {move || {
                                        directory_chrome
                                            .get()
                                            .map_or_else(|| "Files".to_string(), |chrome| chrome.title)
                                    }}
                                </h1>
                            </div>
                            <HeaderIconButton
                                aria_label="Search files"
                                on_click=Callback::new(move |()| search_open.set(true))
                            >
                                <LucideIcon icon=icondata::LuSearch size=22 />
                            </HeaderIconButton> <FilesOptionsMenu />
                        </div>
                    }
                        .into_any()
                }
            }}
        </AppBar>
    }
}

/// Renders a directory entry. Unsupported entry kinds are disabled.
#[component]
fn EntryRow(
    entry: FileEntryDto,
    dir: String,
    now: u64,
    viewing: RwSignal<Option<String>>,
) -> impl IntoView {
    let current_directory = expect_context::<FilesViewState>().current_directory();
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
    let meta = entry_meta(&entry, now).unwrap_or_else(|| {
        if dir_like {
            "Folder".to_string()
        } else {
            "File".to_string()
        }
    });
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
                <span>{if is_link { format!("Link · {meta}") } else { meta }}</span>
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

/// Builds `(label, full_path)` breadcrumbs within an optional profile root.
fn breadcrumb_entries(path: &str, root: Option<&FileAccessRootDto>) -> Vec<(String, String)> {
    let Some(root) = root else {
        return absolute_breadcrumb_entries(path);
    };

    let mut entries = vec![(root.label.clone(), root.path.clone())];
    let Some(relative) = path
        .strip_prefix(&root.path)
        .and_then(|relative| relative.strip_prefix('/'))
    else {
        return entries;
    };
    let mut full_path = root.path.clone();
    for segment in relative.split('/').filter(|segment| !segment.is_empty()) {
        full_path.push('/');
        full_path.push_str(segment);
        entries.push((segment.to_string(), full_path.clone()));
    }
    entries
}

fn absolute_breadcrumb_entries(path: &str) -> Vec<(String, String)> {
    let mut entries = vec![("/".to_string(), "/".to_string())];
    let mut full_path = String::new();
    for segment in path.split('/').filter(|segment| !segment.is_empty()) {
        full_path.push('/');
        full_path.push_str(segment);
        entries.push((segment.to_string(), full_path.clone()));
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

/// Formats a compact byte count for listing metadata.
fn format_file_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;

    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < MB {
        format_decimal(bytes, KB, "KB")
    } else {
        format_decimal(bytes, MB, "MB")
    }
}

fn format_decimal(bytes: u64, unit: u64, suffix: &str) -> String {
    let tenths = (u128::from(bytes) * 10) / u128::from(unit);
    format!("{}.{:01} {suffix}", tenths / 10, tenths % 10)
}

/// Formats a compact age for listing metadata.
fn age_label(now: u64, modified: u64) -> String {
    let secs = now.saturating_sub(modified);
    match secs {
        0..=59 => "now".to_string(),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86_399 => format!("{}h", secs / 3600),
        _ => format!("{}d", secs / 86_400),
    }
}

/// Formats size and modification age for a directory entry.
fn entry_meta(entry: &FileEntryDto, now: u64) -> Option<String> {
    let parts: Vec<String> = [
        entry.size.map(format_file_size),
        entry.modified.map(|m| age_label(now, m)),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crumbs_walk_the_prefixes_from_root() {
        assert_eq!(
            breadcrumb_entries("/home/u", None),
            vec![
                ("/".to_string(), "/".to_string()),
                ("home".to_string(), "/home".to_string()),
                ("u".to_string(), "/home/u".to_string()),
            ]
        );
        assert_eq!(
            breadcrumb_entries("/", None),
            vec![("/".to_string(), "/".to_string())]
        );
    }

    #[test]
    fn crumbs_stop_at_the_profile_root() {
        let root = FileAccessRootDto {
            label: "work".into(),
            path: "/srv/work".into(),
            project_session_name: None,
        };

        assert_eq!(
            breadcrumb_entries("/srv/work/src/api", Some(&root)),
            vec![
                ("work".to_string(), "/srv/work".to_string()),
                ("src".to_string(), "/srv/work/src".to_string()),
                ("api".to_string(), "/srv/work/src/api".to_string()),
            ]
        );
        assert_eq!(
            breadcrumb_entries("/srv/work", Some(&root)),
            vec![("work".to_string(), "/srv/work".to_string())]
        );
    }

    #[test]
    fn join_path_handles_the_root_dir() {
        assert_eq!(join_path("/", "etc"), "/etc");
        assert_eq!(join_path("/home/u", "notes.md"), "/home/u/notes.md");
    }

    #[test]
    fn human_size_scales_units() {
        assert_eq!(format_file_size(532), "532 B");
        assert_eq!(format_file_size(1434), "1.4 KB");
        assert_eq!(format_file_size(2 * 1024 * 1024), "2.0 MB");
    }

    #[test]
    fn age_label_buckets_by_magnitude() {
        assert_eq!(age_label(1000, 990), "now");
        assert_eq!(age_label(1000 + 300, 1000), "5m");
        assert_eq!(age_label(1000 + 7200, 1000), "2h");
        assert_eq!(age_label(1000 + 172_800, 1000), "2d");
    }

    #[test]
    fn entry_meta_joins_size_and_age_for_files() {
        let e = FileEntryDto {
            name: "a.txt".into(),
            kind: FileEntryKindDto::File,
            size: Some(532),
            modified: Some(990),
        };
        assert_eq!(entry_meta(&e, 1000), Some("532 B · now".to_string()));
        let d = FileEntryDto {
            name: "dir".into(),
            kind: FileEntryKindDto::Dir,
            size: None,
            modified: None,
        };
        assert_eq!(entry_meta(&d, 1000), None);
    }
}
