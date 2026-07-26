//! Directory listing, navigation, and presentation.

use leptos::{html, prelude::*, task::spawn_local};
use wire::{FileAccessRootDto, FileEntryDto, FileEntryKindDto, FileListingV2Dto};

use super::{FilesCwd, active_file_access, api, options::FilesOptionsMenu, search};
use crate::{
    app::{Nav, Route, SettingsReturn, open_settings},
    shared::ui::{AppBar, EmptyState, HeaderIconButton, ScreenBody},
    tab_profiles::TabProfilesCtx,
};

#[component]
pub(super) fn FileBrowser(viewing: RwSignal<Option<String>>) -> impl IntoView {
    let files_cwd = use_context::<FilesCwd>().expect("FilesCwd ctx");
    let cwd = files_cwd.0;
    let navigation_generation = files_cwd.2;
    let search_open = RwSignal::new(false);
    let query = RwSignal::new(String::new());
    let submitting = RwSignal::new(false);
    let listing = LocalResource::new(move || {
        let generation = navigation_generation.get();
        let path = cwd.get();
        async move { (generation, api::fetch_listing(path).await) }
    });
    Effect::new(move |_| {
        navigation_generation.get();
        query.set(String::new());
        search_open.set(false);
        submitting.set(false);
    });

    view! {
        <div class="screen">
            <FilesAppBar
                viewing=viewing
                search_open=search_open
                query=query
                submitting=submitting
            />
            <ScreenBody>
                {move || match listing.get() {
                    Some((generation, None)) if generation == navigation_generation.get() => {
                        view! {
                            <EmptyState>"couldn't load directory"</EmptyState>
                            <button
                                class="self-center bg-surface border border-line rounded-[9px] text-accent [font:inherit] text-xs font-semibold py-[9px] px-4 cursor-pointer"
                                on:click=move |_| cwd.set(None)
                            >
                                "go home"
                            </button>
                        }
                            .into_any()
                    }
                    Some(
                        (generation, Some(FileListingV2Dto::ProfileRoot { roots })),
                    ) if generation == navigation_generation.get() => {
                        view! { <ProfileRootRows roots /> }.into_any()
                    }
                    Some(
                        (
                            generation,
                            Some(FileListingV2Dto::Directory { path, parent, root, entries }),
                        ),
                    ) if generation == navigation_generation.get() => {
                        view! {
                            <DirectoryRows
                                path=path
                                parent=parent
                                root=root
                                entries=entries
                                query=query
                                viewing=viewing
                            />
                        }
                            .into_any()
                    }
                    _ => view! { <EmptyState>"loading…"</EmptyState> }.into_any(),
                }}
            </ScreenBody>
        </div>
    }
}

#[component]
fn ProfileRootRows(roots: Vec<FileAccessRootDto>) -> impl IntoView {
    let cwd = use_context::<FilesCwd>().expect("FilesCwd ctx").0;
    if roots.is_empty() {
        let profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");
        let nav = use_context::<Nav>().expect("Nav ctx").0;
        let settings_return = use_context::<SettingsReturn>()
            .expect("SettingsReturn ctx")
            .0;
        let content = move || {
            profiles.config.with(|config| match config {
                None => view! { <span>"loading..."</span> }.into_any(),
                Some(config) if config.active().is_some() => view! {
                    <span class="block">"No project folders in the active tab profile."</span>
                    <span class="mt-2 block">"Add tracked projects in Settings."</span>
                }
                .into_any(),
                Some(_) => view! { <span>"No active tab profile. Choose one in Settings to browse project folders."</span> }
                .into_any(),
            })
        };
        view! {
            <EmptyState>{content}</EmptyState>
            <button
                type="button"
                class="self-center rounded-[9px] border border-line bg-surface px-4 py-[9px] text-xs font-semibold text-accent [font:inherit] cursor-pointer hover:bg-surface2 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                on:click=move |_| open_settings(nav, settings_return, Route::Files)
            >
                "Open Settings"
            </button>
        }
        .into_any()
    } else {
        let roots_for_rows = roots.clone();
        view! {
            <For each=move || roots_for_rows.clone() key=|root| root.path.clone() let:root>
                {
                    let path = root.path.clone();
                    view! {
                        <FileRow on_click=Callback::new(move |()| {
                            cwd.set(Some(path.clone()));
                        })>
                            <span class="flex-1 min-w-0 overflow-hidden text-ellipsis whitespace-nowrap text-[13.5px] font-semibold">
                                {format!("{}/", root.label)}
                            </span>
                            <span class="text-faint text-[18px] font-light flex-none">
                                "\u{203a}"
                            </span>
                        </FileRow>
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
    root: Option<FileAccessRootDto>,
    entries: Vec<FileEntryDto>,
    query: RwSignal<String>,
    viewing: RwSignal<Option<String>>,
) -> impl IntoView {
    let cwd = use_context::<FilesCwd>().expect("FilesCwd ctx").0;
    let dir = path.clone();
    let entries_for_rows = entries.clone();
    let now = now_secs();

    view! {
        <Breadcrumbs path=path root=root />
        {parent
            .map(|path| {
                view! {
                    <FileRow on_click=Callback::new(move |()| {
                        cwd.set(Some(path.clone()));
                    })>
                        <span class="flex-1 min-w-0 overflow-hidden text-ellipsis whitespace-nowrap text-[13.5px] font-semibold">
                            ".."
                        </span>
                        <span class="text-faint text-[18px] font-light flex-none">"\u{203a}"</span>
                    </FileRow>
                }
            })}
        {entries
            .is_empty()
            .then(|| {
                view! { <EmptyState>"empty directory"</EmptyState> }
            })}
        <For
            each=move || {
                let query = query.get();
                if query.is_empty() || search::is_absolute_query(&query) {
                    entries_for_rows.clone()
                } else {
                    search::ranked_entry_indices(&query, &entries_for_rows)
                        .into_iter()
                        .map(|index| entries_for_rows[index].clone())
                        .collect()
                }
            }
            key=|entry| entry.name.clone()
            let:entry
        >
            <EntryRow entry=entry dir=dir.clone() now=now viewing=viewing />
        </For>
    }
}

#[component]
fn Breadcrumbs(path: String, root: Option<FileAccessRootDto>) -> impl IntoView {
    let cwd = use_context::<FilesCwd>().expect("FilesCwd ctx").0;

    view! {
        <div class="flex items-center flex-wrap gap-0.5 pt-1 px-0.5 pb-1.5 font-mono text-[11.5px] border-b border-line">
            {crumbs(&path, root.as_ref())
                .into_iter()
                .enumerate()
                .map(|(i, (label, full))| {
                    view! {
                        {(i > 0)
                            .then(|| {
                                view! { <span class="text-faint">"›"</span> }
                            })}
                        <button
                            class="fscrumb bg-transparent border-0 text-accent [font:inherit] cursor-pointer py-[7px] px-1 max-w-[38vw] overflow-hidden text-ellipsis whitespace-nowrap"
                            on:click=move |_| cwd.set(Some(full.clone()))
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
    viewing: RwSignal<Option<String>>,
    search_open: RwSignal<bool>,
    query: RwSignal<String>,
    submitting: RwSignal<bool>,
) -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;
    let settings_return = use_context::<SettingsReturn>()
        .expect("SettingsReturn ctx")
        .0;
    let files_cwd = use_context::<FilesCwd>().expect("FilesCwd ctx");
    let cwd = files_cwd.0;
    let navigation_generation = files_cwd.2;
    let profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");
    let search_input = NodeRef::<html::Input>::new();

    Effect::new(move |_| {
        if search_open.get()
            && let Some(input) = search_input.get()
        {
            let _ = input.focus();
        }
    });

    view! {
        <AppBar title="" title_visually_hidden=true>
            {move || {
                if search_open.get() {
                    view! {
                        <form
                            class="flex-1 min-w-0 flex items-center gap-1.5"
                            on:submit=move |event| {
                                event.prevent_default();
                                if submitting.get_untracked() {
                                    return;
                                }
                                let Some(path) = search::normalized_absolute_submission(
                                    &query.get_untracked(),
                                ) else {
                                    return;
                                };
                                submitting.set(true);
                                let generation = navigation_generation.get_untracked();
                                let access_key = profiles
                                    .config
                                    .with_untracked(|config| active_file_access(config.as_ref()));
                                spawn_local(async move {
                                    let result = api::fetch_listing(Some(path.clone())).await;
                                    let access_key_current = profiles
                                        .config
                                        .with_untracked(|config| {
                                            active_file_access(config.as_ref())
                                        });
                                    if navigation_generation.get_untracked() != generation
                                        || access_key_current != access_key
                                    {
                                        return;
                                    }
                                    query.set(String::new());
                                    search_open.set(false);
                                    submitting.set(false);
                                    match result {
                                        Some(FileListingV2Dto::Directory { path, .. }) => {
                                            cwd.set(Some(path));
                                        }
                                        Some(FileListingV2Dto::ProfileRoot { .. }) => cwd.set(None),
                                        None => viewing.set(Some(path)),
                                    }
                                });
                            }
                        >
                            <label class="flex-1 min-w-0">
                                <span class="sr-only">"File name or absolute path"</span>
                                <input
                                    node_ref=search_input
                                    class="fssearch w-full h-10 min-w-0 rounded-[9px] border border-line bg-bg px-3 text-[13px] text-text [font:inherit] outline-none placeholder:text-faint focus:border-accent focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-60"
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
                                search::is_absolute_query(&query.get())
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
                                class="fssearch-close grid h-10 w-10 flex-none place-items-center rounded-[9px] border-0 bg-transparent text-lg text-dim cursor-pointer hover:bg-surface hover:text-text focus:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50 disabled:cursor-default"
                                aria-label="Close file search"
                                disabled=move || submitting.get()
                                on:click=move |_| {
                                    query.set(String::new());
                                    search_open.set(false);
                                }
                            >
                                "\u{2715}"
                            </button>
                        </form>
                    }
                        .into_any()
                } else {
                    view! {
                        <div class="ml-auto flex items-center gap-1">
                            <HeaderIconButton
                                aria_label="Search files"
                                on_click=Callback::new(move |()| search_open.set(true))
                            >
                                <span class="text-[19px] leading-none">"\u{2315}"</span>
                            </HeaderIconButton>
                            <FilesOptionsMenu nav=nav settings_return=settings_return />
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
    let cwd = use_context::<FilesCwd>().expect("FilesCwd ctx").0;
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
    let meta = entry_meta(&entry, now);
    let label = if dir_like {
        format!("{}/", entry.name)
    } else {
        entry.name.clone()
    };

    view! {
        <FileRow
            disabled=!openable
            on_click=Callback::new(move |()| {
                if dir_like {
                    cwd.set(Some(full.clone()));
                } else if openable {
                    viewing.set(Some(full.clone()));
                }
            })
        >
            <span class=move || {
                if dir_like {
                    "flex-1 min-w-0 overflow-hidden text-ellipsis whitespace-nowrap text-[13.5px] font-semibold"
                } else {
                    "flex-1 min-w-0 overflow-hidden text-ellipsis whitespace-nowrap text-[13.5px]"
                }
            }>{label}</span>
            {is_link.then(|| view! { <span class="text-faint text-[11px] flex-none">"→"</span> })}
            {meta.map(|m| view! { <span class="text-faint text-[10.5px] flex-none">{m}</span> })}
            {dir_like
                .then(|| {
                    view! { <span class="text-faint text-[18px] font-light flex-none">"›"</span> }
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
) -> impl IntoView {
    view! {
        <button
            class="fsrow flex items-center gap-[9px] w-full text-left bg-transparent border-0 border-b border-line text-inherit [font:inherit] cursor-pointer py-3 px-1.5 min-h-11 disabled:opacity-[0.45] disabled:cursor-default"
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
fn now_secs() -> u64 {
    (js_sys::Date::now() / 1000.0) as u64
}

/// Builds `(label, full_path)` breadcrumbs within an optional profile root.
fn crumbs(path: &str, root: Option<&FileAccessRootDto>) -> Vec<(String, String)> {
    let Some(root) = root else {
        return absolute_crumbs(path);
    };

    let mut out = vec![(root.label.clone(), root.path.clone())];
    let Some(relative) = path
        .strip_prefix(&root.path)
        .and_then(|relative| relative.strip_prefix('/'))
    else {
        return out;
    };
    let mut acc = root.path.clone();
    for segment in relative.split('/').filter(|segment| !segment.is_empty()) {
        acc.push('/');
        acc.push_str(segment);
        out.push((segment.to_string(), acc.clone()));
    }
    out
}

fn absolute_crumbs(path: &str) -> Vec<(String, String)> {
    let mut out = vec![("/".to_string(), "/".to_string())];
    let mut acc = String::new();
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        acc.push('/');
        acc.push_str(seg);
        out.push((seg.to_string(), acc.clone()));
    }
    out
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
fn human_size(bytes: u64) -> String {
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
        entry.size.map(human_size),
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
            crumbs("/home/u", None),
            vec![
                ("/".to_string(), "/".to_string()),
                ("home".to_string(), "/home".to_string()),
                ("u".to_string(), "/home/u".to_string()),
            ]
        );
        assert_eq!(crumbs("/", None), vec![("/".to_string(), "/".to_string())]);
    }

    #[test]
    fn crumbs_stop_at_the_profile_root() {
        let root = FileAccessRootDto {
            label: "work".into(),
            path: "/srv/work".into(),
        };

        assert_eq!(
            crumbs("/srv/work/src/api", Some(&root)),
            vec![
                ("work".to_string(), "/srv/work".to_string()),
                ("src".to_string(), "/srv/work/src".to_string()),
                ("api".to_string(), "/srv/work/src/api".to_string()),
            ]
        );
        assert_eq!(
            crumbs("/srv/work", Some(&root)),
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
        assert_eq!(human_size(532), "532 B");
        assert_eq!(human_size(1434), "1.4 KB");
        assert_eq!(human_size(2 * 1024 * 1024), "2.0 MB");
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
