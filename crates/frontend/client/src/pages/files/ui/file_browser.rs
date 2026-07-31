//! Files directory listing, navigation, and presentation.

use leptos::{html, prelude::*, task::spawn_local};
use models::SessionName;
use wire::{FileAccessRootDto, FileEntryDto, FileEntryKindDto, FileListingV2Dto};

use super::{
    super::{FilesNavigation, FilesPageState, active_file_access_scope, api},
    FilesOptionsMenu,
};
use crate::{
    entities::profiles::{ProjectAppearanceMark, use_get_profiles},
    shared::ui::{AppBar, EmptyState, HeaderIconButton, LucideIcon, ScreenBody},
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
pub(in crate::pages::files) fn FileBrowser(viewing: RwSignal<Option<String>>) -> impl IntoView {
    let files_state = use_context::<FilesPageState>().expect("FilesPageState ctx");
    let current_directory = files_state.current_directory();
    let listing_generation = files_state.listing_generation();
    let search_open = RwSignal::new(false);
    let query = RwSignal::new(String::new());
    let submitting = RwSignal::new(false);
    let directory_chrome = RwSignal::new(None::<DirectoryChrome>);
    let profiles_query = use_get_profiles();
    let listing = api::use_file_listing(move || api::GetFileListing {
        path: current_directory.get(),
        generation: listing_generation.get(),
    });
    let submit_absolute_path = Callback::new(move |path: String| {
        submitting.set(true);
        let generation = listing_generation.get_untracked();
        let profiles = profiles_query.get_untracked().and_then(Result::ok);
        let access_scope = active_file_access_scope(profiles.as_ref());
        let lookup = api::lookup_file_listing(path.clone());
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
        <div class="screen">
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
        </div>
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
        <ScreenBody class="flex-1 overflow-auto min-h-0 flex flex-col px-3.5 pb-4 [&>*]:shrink-0">
            <Transition fallback=move || {
                view! { <EmptyState>"loading…"</EmptyState> }
            }>
                {move || match listing.get() {
                    Some((generation, Err(_))) if generation == listing_generation.get() => {
                        view! {
                            <EmptyState>"couldn't load directory"</EmptyState>
                            <button
                                class="self-center bg-surface border border-line rounded-[9px] text-accent [font:inherit] text-xs font-semibold py-[9px] px-4 cursor-pointer"
                                on:click=move |_| current_directory.set(None)
                            >
                                "go home"
                            </button>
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
    let current_directory = use_context::<FilesPageState>()
        .expect("FilesPageState ctx")
        .current_directory();
    if roots.is_empty() {
        let profiles_query = use_get_profiles();
        let navigation = use_context::<FilesNavigation>().expect("FilesNavigation ctx");
        let content = move || {
            profiles_query.with(|profiles_result| match profiles_result {
                None => view! { <span>"loading..."</span> }.into_any(),
                Some(Err(error)) => view! { <span>{error.to_string()}</span> }.into_any(),
                Some(Ok(profiles)) if profiles.active_profile().is_some() => view! {
                    <span class="block">"No project folders in the active profile."</span>
                    <span class="mt-2 block">"Add tracked projects in Settings."</span>
                }
                .into_any(),
                Some(Ok(_)) => view! { <span>"No active profile. Choose one in Settings to browse project folders."</span> }
                .into_any(),
            })
        };
        view! {
            <EmptyState>{content}</EmptyState>
            <button
                type="button"
                class="self-center rounded-[9px] border border-line bg-surface px-4 py-[9px] text-xs font-semibold text-accent [font:inherit] cursor-pointer hover:bg-surface2 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                on:click=move |_| navigation.open_settings()
            >
                "Open Settings"
            </button>
        }
        .into_any()
    } else {
        let roots_for_rows = roots.clone();
        view! {
            <div class="pb-1 pt-3 text-[11px] font-bold uppercase tracking-[0.12em] text-faint">
                "Project folders"
            </div>
            <For each=move || roots_for_rows.clone() key=|root| root.path.clone() let:root>
                {
                    let path = root.path.clone();
                    let project = project_session_name(root.project_session_name);
                    let label = root.label.clone();
                    let detail = root.path.clone();
                    let file_name = root.label.clone();
                    view! {
                        <FileRow
                            file_name=file_name
                            on_click=Callback::new(move |()| {
                                current_directory.set(Some(path.clone()));
                            })
                        >
                            <ProjectRootMark project=project />
                            <span class="min-w-0 flex-1">
                                <span class="block overflow-hidden text-ellipsis whitespace-nowrap text-[13.5px] font-semibold">
                                    {label}
                                </span>
                                <span class="mt-0.5 block overflow-hidden text-ellipsis whitespace-nowrap font-mono text-[10.5px] text-faint">
                                    {detail}
                                </span>
                            </span>
                            <span class="text-faint">
                                <LucideIcon icon=icondata::LuChevronRight size=18 />
                            </span>
                        </FileRow>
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

    view! {
        {move || {
            profiles_query
                .get()
                .and_then(Result::ok)
                .and_then(|profiles| {
                    let profile = profiles.active_profile()?;
                    profile.project_appearance(project.as_ref()?)
                })
                .map_or_else(
                    || {
                        view! {
                            <span class="grid h-[38px] w-[38px] shrink-0 place-items-center rounded-[10px] bg-surface2 text-accent">
                                <LucideIcon icon=icondata::LuFolderGit2 size=20 />
                            </span>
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
                view! { <EmptyState>"empty directory"</EmptyState> }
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
    let current_directory = use_context::<FilesPageState>()
        .expect("FilesPageState ctx")
        .current_directory();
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
                                class="fscrumb min-h-11 shrink-0 rounded border-0 bg-transparent px-0 py-2 text-dim [font:inherit] cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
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
                            class="fscrumb min-h-11 shrink-0 bg-transparent border-0 [font:inherit] cursor-pointer py-2 px-0 max-w-[44vw] overflow-hidden text-ellipsis whitespace-nowrap rounded focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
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
    let files_state = use_context::<FilesPageState>().expect("FilesPageState ctx");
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
                            class="file-search-bubble flex-1 min-w-0 flex items-center gap-1.5 origin-right"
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
                                <input
                                    node_ref=search_input
                                    class="fssearch w-full h-11 min-w-0 rounded-[11px] border border-line bg-bg px-3.5 text-[13px] text-text [font:inherit] outline-none placeholder:text-faint focus:border-accent focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-60"
                                    aria-label="File name or absolute path"
                                    placeholder="File name or /absolute/path"
                                    autofocus
                                    disabled=move || submitting.get()
                                    prop:value=move || query.get()
                                    on:input=move |event| {
                                        query.set(event_target_value(&event));
                                    }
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
                            <button
                                type="button"
                                class="fssearch-close grid h-11 w-11 flex-none place-items-center rounded-[11px] border-0 bg-transparent text-dim cursor-pointer hover:bg-surface hover:text-text focus:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50 disabled:cursor-default"
                                aria-label="Close file search"
                                disabled=move || submitting.get()
                                on:click=move |_| {
                                    query.set(String::new());
                                    search_open.set(false);
                                }
                            >
                                <LucideIcon icon=icondata::LuX size=21 />
                            </button>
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
                                                    <button
                                                        type="button"
                                                        class="shell-nav -ml-2 grid h-11 w-11 shrink-0 place-items-center rounded-[11px] border border-line bg-surface text-accent cursor-pointer active:scale-[0.96] focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                                                        aria-label="Back to parent folder"
                                                        on:click=move |_| {
                                                            match &destination {
                                                                DirectoryBackDestination::ProfileRoot => {
                                                                    current_directory.set(None);
                                                                }
                                                                DirectoryBackDestination::Directory(path) => {
                                                                    current_directory.set(Some(path.clone()));
                                                                }
                                                            }
                                                        }
                                                    >
                                                        <LucideIcon icon=icondata::LuArrowLeft size=22 />
                                                    </button>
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
                                <h1 class="files-title min-w-0 flex-1 truncate text-[19px] font-bold tracking-[-0.02em]">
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
    let current_directory = use_context::<FilesPageState>()
        .expect("FilesPageState ctx")
        .current_directory();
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
        <FileRow
            file_name=label.clone()
            disabled=!openable
            on_click=Callback::new(move |()| {
                if dir_like {
                    current_directory.set(Some(full.clone()));
                } else if openable {
                    viewing.set(Some(full.clone()));
                }
            })
        >
            <span
                class="grid h-10 w-10 shrink-0 place-items-center rounded-[11px] border border-line bg-surface2 text-text"
                aria-hidden="true"
            >
                <LucideIcon icon=icon size=22 />
            </span>
            <span class="min-w-0 flex-1">
                <span class="block overflow-hidden text-ellipsis whitespace-nowrap text-[15.5px] font-medium tracking-[-0.01em]">
                    {label}
                </span>
                <span class="mt-0.5 block overflow-hidden text-ellipsis whitespace-nowrap text-[11.5px] text-faint">
                    {if is_link { format!("Link · {meta}") } else { meta }}
                </span>
            </span>
            {dir_like
                .then(|| {
                    view! {
                        <span class="shrink-0 text-faint">
                            <LucideIcon icon=icondata::LuChevronRight size=18 />
                        </span>
                    }
                })}
        </FileRow>
    }
}

/// Renders the `fsrow` button shell shared by the parent-directory row and each entry row.
#[component]
fn FileRow(
    children: Children,
    on_click: Callback<()>,
    #[prop(optional)] disabled: bool,
    #[prop(optional)] file_name: Option<String>,
) -> impl IntoView {
    view! {
        <button
            class="fsrow flex min-h-[56px] items-center gap-3 w-full text-left bg-transparent border-0 border-b border-line text-inherit [font:inherit] cursor-pointer py-1.5 px-1 hover:bg-surface/60 focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent disabled:opacity-[0.45] disabled:cursor-default"
            data-file-name=file_name
            disabled=disabled
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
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
