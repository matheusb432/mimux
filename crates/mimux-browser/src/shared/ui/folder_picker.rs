//! Dialog-based folder selection built from the shared filesystem browser.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;

use super::{
    dialog::{
        DialogActions, DialogModal, DialogModalSize, DialogRoot, DialogTrigger,
        DialogTriggerPresentation, use_dialog_control,
    },
    file_system_browser::{
        DirectoryBreadcrumbs, DirectoryDestination, FileSystemEntryRow, FileSystemRowKind,
        absolute_directory_breadcrumbs, file_name, join_directory_path,
    },
    icon_button::{IconButton, IconButtonVariant},
    lucide_icon::LucideIcon,
    search_input::{SearchInput, SearchInputTrigger, use_search_input},
    status_state::{StatusState, StatusStateVariant},
    text_input::TextInput,
};

/// User-facing copy supplied by the feature that hosts a [`FolderPicker`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderPickerLabels {
    pub trigger: String,
    pub title: String,
    pub description: String,
    pub choose: String,
    pub close: String,
    pub parent_directory: String,
    pub folder: String,
    pub empty: String,
    pub loading: String,
    pub search: String,
    pub search_placeholder: String,
    pub close_search: String,
    pub no_matches: String,
}

/// One directory that can be opened from the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
struct FolderPickerEntry {
    name: String,
    path: String,
}

/// A loaded directory and its immediate child directories.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderPickerDirectory {
    path: String,
    parent: Option<String>,
    directories: Vec<FolderPickerEntry>,
}

impl FolderPickerDirectory {
    /// Creates a loaded directory from its child directory names.
    pub fn new(
        path: impl Into<String>,
        parent: Option<String>,
        directory_names: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        let path = path.into();
        let directories = directory_names
            .into_iter()
            .map(Into::into)
            .map(|name| FolderPickerEntry {
                path: join_directory_path(&path, &name),
                name,
            })
            .collect();
        Self {
            path,
            parent,
            directories,
        }
    }
}

/// Current asynchronous state of a [`FolderPicker`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderPickerState {
    Loading,
    Ready(FolderPickerDirectory),
    Error(String),
}

/// Opens a filesystem browser in a dialog and returns the chosen directory to its caller.
///
/// Data loading remains caller-owned: `on_navigate` requests another directory, while `state`
/// supplies the corresponding loading, error, or ready snapshot.
#[component]
pub fn FolderPicker(
    state: Signal<FolderPickerState>,
    labels: FolderPickerLabels,
    on_navigate: Callback<String>,
    on_select: Callback<String>,
    #[prop(optional, into)] trigger_test_id: Option<String>,
    #[prop(optional)] on_open: Option<Callback<()>>,
) -> impl IntoView {
    let labels = StoredValue::new(labels);
    let open = RwSignal::new(false);
    Effect::new(move |previous| {
        let is_open = open.get();
        if is_open
            && previous != Some(true)
            && let Some(on_open) = on_open
        {
            on_open.run(());
        }
        is_open
    });
    let trigger_test_id = trigger_test_id.unwrap_or_else(|| "folder-picker-trigger".to_owned());

    view! {
        <DialogRoot open>
            <DialogTrigger
                presentation=DialogTriggerPresentation::FullWidthDashed
                test_id=trigger_test_id.clone()
            >
                {labels.with_value(|labels| labels.trigger.clone())}
            </DialogTrigger>
            <FolderPickerDialog state labels on_navigate on_select />
        </DialogRoot>
    }
}

#[component]
fn FolderPickerDialog(
    state: Signal<FolderPickerState>,
    labels: StoredValue<FolderPickerLabels>,
    on_navigate: Callback<String>,
    on_select: Callback<String>,
) -> impl IntoView {
    let dialog = use_dialog_control();
    let query = RwSignal::new(String::new());
    let show_hidden = RwSignal::new(false);
    let i18n = use_i18n();
    let search = use_search_input();
    let path_draft = RwSignal::new(None::<String>);
    let path_value = Signal::derive(move || {
        path_draft.get().unwrap_or_else(|| {
            state.with(|state| match state {
                FolderPickerState::Ready(directory) => directory.path.clone(),
                FolderPickerState::Loading | FolderPickerState::Error(_) => String::new(),
            })
        })
    });
    let navigate = Callback::new(move |path: String| {
        path_draft.set(Some(path.clone()));
        query.set(String::new());
        search.dismiss();
        on_navigate.run(path);
    });

    view! {
        <DialogModal
            title=labels.with_value(|labels| labels.title.clone())
            description=""
            size=DialogModalSize::Expanded
            close_label=labels.with_value(|labels| labels.close.clone())
            on_close=Callback::new(move |()| {
                path_draft.set(None);
                query.set(String::new());
                search.dismiss();
            })
        >
            <p class="sr-only">{labels.with_value(|labels| labels.description.clone())}</p>
            <FolderPickerPath
                path=path_value
                on_input=Callback::new(move |path| path_draft.set(Some(path)))
                on_navigate=navigate
            />
            <div class="min-h-0 flex-1 overflow-y-auto">
                {move || match state.get() {
                    FolderPickerState::Loading => {
                        view! {
                            <StatusState
                                message=labels.with_value(|labels| labels.loading.clone())
                                variant=StatusStateVariant::Loading
                            />
                        }
                            .into_any()
                    }
                    FolderPickerState::Error(message) => {
                        view! { <StatusState message variant=StatusStateVariant::Error /> }
                            .into_any()
                    }
                    FolderPickerState::Ready(directory) => {
                        view! {
                            <div class="relative mb-2 flex min-h-11 items-center justify-between gap-2">
                                <h3 class="min-w-0 truncate text-sm font-semibold">
                                    {file_name(&directory.path)}
                                </h3>
                                <SearchInputTrigger
                                    controller=search
                                    aria_label=labels.with_value(|labels| labels.search.clone())
                                    test_id="folder-picker-search-trigger"
                                />
                                <SearchInput
                                    controller=search
                                    query
                                    aria_label=labels.with_value(|labels| labels.search.clone())
                                    placeholder=labels
                                        .with_value(|labels| labels.search_placeholder.clone())
                                    close_aria_label=labels
                                        .with_value(|labels| labels.close_search.clone())
                                    input_test_id="folder-picker-search-input"
                                    close_test_id="folder-picker-search-close"
                                    max_length=4096
                                    on_submit=Callback::new(move |query: String| {
                                        let path = query.trim();
                                        if path.starts_with('/') {
                                            navigate.run(path.to_owned());
                                        }
                                    })
                                />
                            </div>
                            <label class="flex min-h-11 items-center gap-2 text-sm text-dim">
                                <input
                                    type="checkbox"
                                    prop:checked=move || show_hidden.get()
                                    on:change=move |event| {
                                        show_hidden.set(event_target_checked(&event));
                                    }
                                />
                                {move || t_string!(i18n, directory_picker.show_hidden)}
                            </label>
                            <FolderPickerListing
                                directory
                                labels
                                query
                                show_hidden
                                on_navigate=navigate
                            />
                        }
                            .into_any()
                    }
                }}
            </div>
            <DialogActions slot:actions>
                <FolderPickerSelection
                    state
                    label=labels.with_value(|labels| labels.choose.clone())
                    on_select=Callback::new(move |path| {
                        query.set(String::new());
                        search.dismiss();
                        on_select.run(path);
                        dialog.close();
                    })
                />
            </DialogActions>
        </DialogModal>
    }
}

#[component]
fn FolderPickerPath(
    path: Signal<String>,
    on_input: Callback<String>,
    on_navigate: Callback<String>,
) -> impl IntoView {
    let i18n = use_i18n();
    let navigate = Callback::new(move |()| {
        let value = path.get_untracked();
        let value = value.trim();
        if value.starts_with('/') {
            on_navigate.run(value.to_owned());
        }
    });
    view! {
        <div class="mb-2 flex items-center gap-2">
            <TextInput
                value=path
                on_input
                placeholder="/"
                aria_label=t_string!(i18n, directory_picker.path).to_owned()
                test_id="folder-picker-path-input"
                on_keydown=Callback::new(move |event: leptos::ev::KeyboardEvent| {
                    if event.key() == "Enter" {
                        event.prevent_default();
                        navigate.run(());
                    }
                })
            />
            <IconButton
                disabled=Signal::derive(move || !path.get().trim().starts_with('/'))
                on_click=navigate
            >
                <LucideIcon icon=icondata::LuArrowRight size=18 />
            </IconButton>
        </div>
    }
}

#[component]
fn FolderPickerSelection(
    state: Signal<FolderPickerState>,
    label: String,
    on_select: Callback<String>,
) -> impl IntoView {
    let i18n = use_i18n();
    let directory_path = Signal::derive(move || {
        state.with(|state| match state {
            FolderPickerState::Ready(directory) => Some(directory.path.clone()),
            FolderPickerState::Loading | FolderPickerState::Error(_) => None,
        })
    });
    let disabled = Signal::derive(move || directory_path.with(Option::is_none));

    view! {
        <div class="ui-folder-picker-footer">
            <label class="ui-folder-picker-directory">
                <span class="sr-only">{move || t_string!(i18n, directory_picker.destination)}</span>
                <textarea
                    class="w-full resize-none rounded-lg border border-line bg-bg p-2 font-mono text-xs text-dim"
                    rows=move || {
                        directory_path
                            .with(|path| {
                                path.as_ref()
                                    .map_or(2, |path| path.chars().count().div_ceil(32).clamp(2, 4))
                            })
                    }
                    readonly
                    prop:value=move || directory_path.get().unwrap_or_default()
                    on:focus=move |event| {
                        event_target::<web_sys::HtmlTextAreaElement>(&event).select();
                    }
                ></textarea>
            </label>
            <IconButton
                variant=IconButtonVariant::Primary
                aria_label=label
                disabled
                on_click=Callback::new(move |()| {
                    if let Some(path) = directory_path.get_untracked() {
                        on_select.run(path);
                    }
                })
            >
                <LucideIcon icon=icondata::LuCheck size=24 />
            </IconButton>
        </div>
    }
}

#[component]
fn FolderPickerListing(
    directory: FolderPickerDirectory,
    labels: StoredValue<FolderPickerLabels>,
    query: RwSignal<String>,
    show_hidden: RwSignal<bool>,
    on_navigate: Callback<String>,
) -> impl IntoView {
    let directories = StoredValue::new(directory.directories);
    let filtered = Memo::new(move |_| {
        let query = query.get().trim().to_lowercase();
        directories.with_value(|directories| {
            directories
                .iter()
                .filter(|entry| {
                    (show_hidden.get() || !entry.name.starts_with('.'))
                        && (query.starts_with('/') || entry.name.to_lowercase().contains(&query))
                })
                .cloned()
                .collect::<Vec<_>>()
        })
    });

    view! {
        <DirectoryBreadcrumbs
            entries=absolute_directory_breadcrumbs(&directory.path)
            on_navigate=Callback::new(move |destination| {
                if let DirectoryDestination::Directory(path) = destination {
                    on_navigate.run(path);
                }
            })
        />
        {directory
            .parent
            .map(|parent| {
                view! {
                    <FileSystemEntryRow
                        label=".."
                        detail=labels.with_value(|labels| labels.parent_directory.clone())
                        kind=FileSystemRowKind::ParentDirectory
                        aria_label=labels.with_value(|labels| labels.parent_directory.clone())
                        on_click=Callback::new(move |()| on_navigate.run(parent.clone()))
                    />
                }
            })}
        <Show when=move || filtered.with(Vec::is_empty)>
            <StatusState
                message=if directories.with_value(Vec::is_empty) {
                    labels.with_value(|labels| labels.empty.clone())
                } else {
                    labels.with_value(|labels| labels.no_matches.clone())
                }
                variant=StatusStateVariant::Empty
            />
        </Show>
        <For each=move || filtered.get() key=|directory| directory.path.clone() let:directory>
            <FileSystemEntryRow
                label=directory.name.clone()
                detail=labels.with_value(|labels| labels.folder.clone())
                kind=FileSystemRowKind::Directory
                aria_label=directory.name
                on_click=Callback::new(move |()| on_navigate.run(directory.path.clone()))
            />
        </For>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_builds_child_paths_from_names() {
        let directory = FolderPickerDirectory::new(
            "/home/developer",
            Some("/home".to_owned()),
            ["projects", "tools"],
        );

        assert_eq!(
            directory,
            FolderPickerDirectory {
                path: "/home/developer".to_owned(),
                parent: Some("/home".to_owned()),
                directories: vec![
                    FolderPickerEntry {
                        name: "projects".to_owned(),
                        path: "/home/developer/projects".to_owned(),
                    },
                    FolderPickerEntry {
                        name: "tools".to_owned(),
                        path: "/home/developer/projects".to_owned(),
                    },
                ],
            }
        );
    }
}
