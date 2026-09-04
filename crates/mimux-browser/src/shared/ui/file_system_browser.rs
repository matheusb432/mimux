//! Reusable filesystem navigation and list presentation.

use leptos::prelude::*;

use super::{
    chevron::Chevron,
    file_icon::{FileIcon, FileIconKind},
    highlighted_text::HighlightedText,
    icon_tile::{IconTile, IconTileSize, IconTileTone},
    list_item_text::{ListItemText, ListItemTextPresentation},
    list_row::{ListRow, ListRowPresentation},
    lucide_icon::LucideIcon,
};

/// Identifies a destination exposed by filesystem breadcrumbs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DirectoryDestination {
    /// Returns to a caller-owned virtual collection above the filesystem roots.
    Collection,
    /// Opens a canonical directory path.
    Directory(String),
}

/// Describes one navigable segment in a filesystem breadcrumb trail.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryBreadcrumb {
    label: String,
    destination: DirectoryDestination,
}

impl DirectoryBreadcrumb {
    /// Creates a breadcrumb that returns to a caller-owned virtual collection.
    pub fn collection(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            destination: DirectoryDestination::Collection,
        }
    }

    /// Creates a breadcrumb that opens a directory.
    pub fn directory(label: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            destination: DirectoryDestination::Directory(path.into()),
        }
    }
}

/// Builds a breadcrumb trail for a canonical absolute directory.
pub fn absolute_directory_breadcrumbs(path: &str) -> Vec<DirectoryBreadcrumb> {
    let mut entries = vec![DirectoryBreadcrumb::directory("/", "/")];
    let mut full_path = String::new();
    for segment in path.split('/').filter(|segment| !segment.is_empty()) {
        full_path.push('/');
        full_path.push_str(segment);
        entries.push(DirectoryBreadcrumb::directory(segment, full_path.clone()));
    }
    entries
}

/// Joins a canonical absolute directory and one entry name.
pub fn join_directory_path(directory: &str, name: &str) -> String {
    if directory == "/" {
        format!("/{name}")
    } else {
        format!("{directory}/{name}")
    }
}

/// Renders a horizontally scrollable, navigable filesystem breadcrumb trail.
#[component]
pub fn DirectoryBreadcrumbs(
    entries: Vec<DirectoryBreadcrumb>,
    on_navigate: Callback<DirectoryDestination>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    let current = entries.len().saturating_sub(1);
    let test_id = StoredValue::new(test_id);

    view! {
        <div class="flex min-h-11 items-center gap-2 overflow-x-auto whitespace-nowrap border-b border-line font-mono text-xs">
            {entries
                .into_iter()
                .enumerate()
                .map(|(index, entry)| {
                    let active = index == current;
                    let destination = entry.destination;
                    let test_id = test_id.get_value();
                    view! {
                        {(index > 0)
                            .then(|| {
                                view! {
                                    <span class="shrink-0 text-faint" aria-hidden="true">
                                        "/"
                                    </span>
                                }
                            })}
                        <button
                            type="button"
                            data-testid=test_id
                            class="min-h-11 max-w-[44vw] shrink-0 cursor-pointer overflow-hidden text-ellipsis whitespace-nowrap rounded border-0 bg-transparent px-0 py-2 hover:text-text focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                            class:text-accent=active
                            class:text-dim=!active
                            aria-current=active.then_some("page")
                            on:click=move |_| on_navigate.run(destination.clone())
                        >
                            {entry.label}
                        </button>
                    }
                })
                .collect_view()}
        </div>
    }
}

/// Selects the icon and navigation affordance for a filesystem row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileSystemRowKind {
    Directory,
    File,
    ParentDirectory,
}

/// Selects the density of a [`FileSystemEntryRow`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum FileSystemEntryRowPresentation {
    /// Uses the standard full-page list rhythm.
    #[default]
    Standard,
    /// Uses the compact rhythm of a popover menu.
    CompactMenu,
}

/// Renders a filesystem entry using the canonical Files-view row layout.
#[component]
pub fn FileSystemEntryRow(
    #[prop(into)] label: String,
    #[prop(optional, into)] detail: Option<String>,
    kind: FileSystemRowKind,
    on_click: Callback<()>,
    #[prop(optional)] presentation: FileSystemEntryRowPresentation,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional)] label_match_indices: Vec<usize>,
    #[prop(optional)] detail_match_indices: Vec<usize>,
    #[prop(optional, into)] match_test_id: Option<String>,
) -> impl IntoView {
    let data_file_name = label.clone();
    let test_id = test_id.unwrap_or_else(|| "file-system-row".to_owned());
    let aria_label = aria_label.unwrap_or_else(|| label.clone());
    let icon_label = label.clone();
    let match_test_id = match_test_id.unwrap_or_default();
    let navigates = kind != FileSystemRowKind::File;
    let (
        list_row_presentation,
        icon_tile_size,
        text_presentation,
        file_icon_size,
        navigation_icon_size,
    ) = match presentation {
        FileSystemEntryRowPresentation::Standard => (
            ListRowPresentation::Standard,
            IconTileSize::Standard,
            ListItemTextPresentation::Truncated,
            24,
            22,
        ),
        FileSystemEntryRowPresentation::CompactMenu => (
            ListRowPresentation::CompactMenu,
            IconTileSize::Compact,
            ListItemTextPresentation::CompactMenu,
            20,
            18,
        ),
    };
    let icon = match kind {
        FileSystemRowKind::Directory => {
            view! { <FileIcon label=icon_label kind=FileIconKind::Folder size=file_icon_size /> }
                .into_any()
        }
        FileSystemRowKind::File => {
            view! { <FileIcon label=icon_label kind=FileIconKind::File size=file_icon_size /> }
                .into_any()
        }
        FileSystemRowKind::ParentDirectory => {
            view! { <LucideIcon icon=icondata::LuFolderUp size=navigation_icon_size /> }.into_any()
        }
    };

    view! {
        <ListRow
            presentation=list_row_presentation
            test_id
            data_file_name
            disabled
            aria_label
            on_click
        >
            <IconTile size=icon_tile_size tone=IconTileTone::Neutral>
                {icon}
            </IconTile>
            <ListItemText presentation=text_presentation>
                <span>
                    <HighlightedText
                        text=label
                        indices=label_match_indices
                        match_test_id=match_test_id.clone()
                    />
                </span>
                {detail
                    .map(|detail| {
                        view! {
                            <span>
                                <HighlightedText
                                    text=detail
                                    indices=detail_match_indices.clone()
                                    match_test_id=match_test_id.clone()
                                />
                            </span>
                        }
                    })}
            </ListItemText>
            {navigates.then(|| view! { <Chevron /> })}
        </ListRow>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_breadcrumbs_walk_path_prefixes() {
        assert_eq!(
            absolute_directory_breadcrumbs("/home/developer"),
            vec![
                DirectoryBreadcrumb::directory("/", "/"),
                DirectoryBreadcrumb::directory("home", "/home"),
                DirectoryBreadcrumb::directory("developer", "/home/developer"),
            ]
        );
        assert_eq!(
            absolute_directory_breadcrumbs("/"),
            vec![DirectoryBreadcrumb::directory("/", "/")]
        );
    }

    #[test]
    fn joining_an_entry_preserves_the_root_path() {
        assert_eq!(join_directory_path("/", "etc"), "/etc");
        assert_eq!(
            join_directory_path("/home/developer", "notes.md"),
            "/home/developer/notes.md"
        );
    }
}
