//! Files tab: a Termius-style read-only browser over the box's filesystem.
//! `FileBrowser` lists a directory via `/fs/list` (breadcrumb + rows);
//! tapping a file swaps to `FileViewer` (`/fs/read` → `<pre>` text or `<img>`).
//! Pure path/label helpers live at the bottom and unit-test on the host.

pub mod api;

use api::FileContent;
use leptos::prelude::*;
use wire::{FsEntry, FsEntryKind};

use crate::{
    app::{Nav, Route, SettingsReturn, open_settings},
    shared::ui::{AppBar, EmptyState, HeaderIconButton, ScreenBody},
};

/// The Files tab's current directory (`None` = server home). Provided at App
/// level so the location survives tab switches.
#[derive(Clone, Copy)]
pub struct FilesCwd(pub RwSignal<Option<String>>);

#[component]
pub fn FilesView() -> impl IntoView {
    let viewing = RwSignal::new(None::<String>);
    view! {
        {move || match viewing.get() {
            Some(path) => view! { <FileViewer path=path viewing=viewing /> }.into_any(),
            None => view! { <FileBrowser viewing=viewing /> }.into_any(),
        }}
    }
}

#[component]
fn FileBrowser(viewing: RwSignal<Option<String>>) -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;
    let settings_return = use_context::<SettingsReturn>()
        .expect("SettingsReturn ctx")
        .0;
    let cwd = use_context::<FilesCwd>().expect("FilesCwd ctx").0;
    let listing = LocalResource::new(move || {
        let path = cwd.get();
        async move { api::fetch_listing(path).await }
    });

    view! {
        <div class="screen">
            <AppBar title="">
                <div class="ml-auto flex items-center gap-1">
                    <HeaderIconButton
                        aria_label="Search files"
                        on_click=Callback::new(move |()| {})
                        class="grid place-items-center w-10 h-10 rounded-[9px] bg-transparent border-0 text-faint cursor-default"
                    >
                        <span class="text-[19px] leading-none">"\u{2315}"</span>
                    </HeaderIconButton>
                    <FilesOptionsMenu nav=nav settings_return=settings_return />
                </div>
            </AppBar>
            <ScreenBody>
                {move || match listing.get() {
                    None => view! { <EmptyState>"loading…"</EmptyState> }.into_any(),
                    Some(None) => {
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
                    Some(Some(l)) => {
                        let dir = l.path.clone();
                        let entries = l.entries.clone();
                        let now = now_secs();
                        view! {
                            <div class="flex items-center flex-wrap gap-0.5 pt-1 px-0.5 pb-1.5 font-mono text-[11.5px] border-b border-line">
                                {crumbs(&l.path)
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
                            {l
                                .parent
                                .clone()
                                .map(|p| {
                                    view! {
                                        <button
                                            class="fsrow flex items-center gap-[9px] w-full text-left bg-transparent border-0 border-b border-line text-inherit [font:inherit] cursor-pointer py-3 px-1.5 min-h-11"
                                            on:click=move |_| cwd.set(Some(p.clone()))
                                        >
                                            <span class="flex-1 min-w-0 overflow-hidden text-ellipsis whitespace-nowrap text-[13.5px] font-semibold">
                                                ".."
                                            </span>
                                            <span class="text-faint text-[18px] font-light flex-none">
                                                "›"
                                            </span>
                                        </button>
                                    }
                                })}
                            {entries
                                .is_empty()
                                .then(|| {
                                    view! { <EmptyState>"empty directory"</EmptyState> }
                                })}
                            <For each=move || entries.clone() key=|e| e.name.clone() let:e>
                                <EntryRow entry=e dir=dir.clone() now=now viewing=viewing />
                            </For>
                        }
                            .into_any()
                    }
                }}
            </ScreenBody>
        </div>
    }
}

#[component]
fn FilesOptionsMenu(nav: RwSignal<Route>, settings_return: RwSignal<Route>) -> impl IntoView {
    let open = RwSignal::new(false);

    view! {
        <div class="relative">
            <HeaderIconButton
                aria_label="Files options"
                on_click=Callback::new(move |()| open.update(|is_open| *is_open = !*is_open))
            >
                <span class="text-[22px] leading-none">"\u{22EE}"</span>
            </HeaderIconButton>
            {move || {
                if open.get() {
                    view! {
                        <div class="absolute right-0 top-[calc(100%+6px)] z-20 min-w-36 overflow-hidden rounded-lg border border-line bg-surface shadow-[0_12px_28px_rgba(0,0,0,0.35)]">
                            <button
                                type="button"
                                class="block w-full bg-transparent border-0 text-left text-text [font:inherit] text-[13px] font-semibold py-2.5 px-3.5 cursor-pointer hover:bg-surface2"
                                on:click=move |_| {
                                    open.set(false);
                                    open_settings(nav, settings_return, Route::Files);
                                }
                            >
                                "Settings"
                            </button>
                        </div>
                    }
                        .into_any()
                } else {
                    ().into_any()
                }
            }}
        </div>
    }
}

/// One listing row. Directories navigate, files open the viewer, `Other`
/// entries (sockets, broken links, …) render disabled.
#[component]
fn EntryRow(
    entry: FsEntry,
    dir: String,
    now: u64,
    viewing: RwSignal<Option<String>>,
) -> impl IntoView {
    let cwd = use_context::<FilesCwd>().expect("FilesCwd ctx").0;
    let full = join_path(&dir, &entry.name);
    let dir_like = entry.kind.is_dir_like();
    let openable = dir_like || matches!(entry.kind, FsEntryKind::File | FsEntryKind::SymlinkFile);
    let is_link = matches!(
        entry.kind,
        FsEntryKind::SymlinkDir | FsEntryKind::SymlinkFile
    );
    let meta = entry_meta(&entry, now);
    let label = if dir_like {
        format!("{}/", entry.name)
    } else {
        entry.name.clone()
    };

    view! {
        <button
            class="fsrow flex items-center gap-[9px] w-full text-left bg-transparent border-0 border-b border-line text-inherit [font:inherit] cursor-pointer py-3 px-1.5 min-h-11 disabled:opacity-[0.45] disabled:cursor-default"
            disabled=!openable
            on:click=move |_| {
                if dir_like {
                    cwd.set(Some(full.clone()));
                } else if openable {
                    viewing.set(Some(full.clone()));
                }
            }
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
        </button>
    }
}

#[component]
fn FileViewer(path: String, viewing: RwSignal<Option<String>>) -> impl IntoView {
    let name = file_name(&path);
    let body = if is_image_name(&path) {
        let src = api::read_url(&path);
        view! { <img class="max-w-full h-auto my-2.5 mx-auto" src=src alt=name.clone() /> }
            .into_any()
    } else {
        let fetch_path = path.clone();
        let content = LocalResource::new(move || {
            let p = fetch_path.clone();
            async move { api::fetch_file(&p).await }
        });
        view! {
            {move || match content.get() {
                None => view! { <EmptyState>"loading…"</EmptyState> }.into_any(),
                Some(FileContent::Text(t)) => {
                    view! {
                        <pre class="fspre font-mono text-[11.5px] leading-[1.5] whitespace-pre overflow-auto [-webkit-overflow-scrolling:touch] pt-2 px-1 pb-3.5 flex-1 min-h-0">
                            {t}
                        </pre>
                    }
                        .into_any()
                }
                Some(FileContent::Binary) => {
                    view! { <EmptyState>"binary file — no preview"</EmptyState> }.into_any()
                }
                Some(FileContent::Error(e)) => {
                    view! { <div class="text-danger text-[12.5px] text-center py-10">{e}</div> }
                        .into_any()
                }
            }}
        }
        .into_any()
    };

    view! {
        <div class="screen">
            <AppBar
                title=name
                on_back=Callback::new(move |()| viewing.set(None))
                back_label="Back to file list"
            />
            <ScreenBody>{body}</ScreenBody>
        </div>
    }
}

/// Wall-clock unix seconds via the browser clock (see `browser_now` in app.rs
/// for why `OffsetDateTime::now_utc` is unavailable on this target).
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Date::now returns non-negative unix milliseconds; seconds fit u64"
)]
fn now_secs() -> u64 {
    (js_sys::Date::now() / 1000.0) as u64
}

/// Breadcrumb segments for an absolute path: `(label, full-path)` pairs from
/// the root down, so each crumb navigates to its prefix.
fn crumbs(path: &str) -> Vec<(String, String)> {
    let mut out = vec![("/".to_string(), "/".to_string())];
    let mut acc = String::new();
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        acc.push('/');
        acc.push_str(seg);
        out.push((seg.to_string(), acc.clone()));
    }
    out
}

/// Join a listing directory and an entry name (`dir` is canonical-absolute).
fn join_path(dir: &str, name: &str) -> String {
    if dir == "/" {
        format!("/{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// The last path segment, for the viewer title.
fn file_name(path: &str) -> String {
    path.rsplit('/')
        .find(|s| !s.is_empty())
        .unwrap_or("/")
        .to_string()
}

/// Extensions rendered via `<img>` instead of the text viewer.
fn is_image_name(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or_default().to_lowercase();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "bmp" | "avif"
    )
}

/// Compact byte count for a row's meta ("532 B", "1.4 KB", "2.0 MB").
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

/// Compact age for a row's meta ("now", "5m", "3h", "2d").
fn age_label(now: u64, modified: u64) -> String {
    let secs = now.saturating_sub(modified);
    match secs {
        0..=59 => "now".to_string(),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86_399 => format!("{}h", secs / 3600),
        _ => format!("{}d", secs / 86_400),
    }
}

/// The right-hand meta text for a row: "size · age" for file-likes, age alone
/// for directories, `None` when nothing is known.
fn entry_meta(entry: &FsEntry, now: u64) -> Option<String> {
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
            crumbs("/home/u"),
            vec![
                ("/".to_string(), "/".to_string()),
                ("home".to_string(), "/home".to_string()),
                ("u".to_string(), "/home/u".to_string()),
            ]
        );
        assert_eq!(crumbs("/"), vec![("/".to_string(), "/".to_string())]);
    }

    #[test]
    fn join_path_handles_the_root_dir() {
        assert_eq!(join_path("/", "etc"), "/etc");
        assert_eq!(join_path("/home/u", "notes.md"), "/home/u/notes.md");
    }

    #[test]
    fn file_name_takes_the_last_segment() {
        assert_eq!(file_name("/home/u/notes.md"), "notes.md");
        assert_eq!(file_name("/"), "/");
    }

    #[test]
    fn image_names_match_by_extension_case_insensitively() {
        assert!(is_image_name("/x/shot.PNG"));
        assert!(is_image_name("/x/pic.jpeg"));
        assert!(!is_image_name("/x/notes.md"));
        assert!(!is_image_name("/x/Makefile"));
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
        let e = FsEntry {
            name: "a.txt".into(),
            kind: FsEntryKind::File,
            size: Some(532),
            modified: Some(990),
        };
        assert_eq!(entry_meta(&e, 1000), Some("532 B · now".to_string()));
        let d = FsEntry {
            name: "dir".into(),
            kind: FsEntryKind::Dir,
            size: None,
            modified: None,
        };
        assert_eq!(entry_meta(&d, 1000), None);
    }
}
