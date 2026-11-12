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
        absolute_directory_breadcrumbs, join_directory_path,
    },
    icon_button::{IconButton, IconButtonVariant},
    lucide_icon::LucideIcon,
    status_state::{StatusState, StatusStateVariant},
    text_input::{TextInput, TextInputType},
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
    pub clear_search: String,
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
/// Supplying `open` lets the caller use its own trigger instead of the browse button.
#[component]
pub fn FolderPicker(
    state: Signal<FolderPickerState>,
    labels: FolderPickerLabels,
    on_navigate: Callback<String>,
    on_select: Callback<String>,
    #[prop(optional)] open: Option<RwSignal<bool>>,
    #[prop(optional, into)] trigger_test_id: Option<String>,
    #[prop(optional)] on_open: Option<Callback<()>>,
) -> impl IntoView {
    let labels = StoredValue::new(labels);
    let show_trigger = open.is_none();
    let open = open.unwrap_or_else(|| RwSignal::new(false));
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
            {show_trigger
                .then(|| {
                    view! {
                        <DialogTrigger
                            presentation=DialogTriggerPresentation::FullWidthDashed
                            test_id=trigger_test_id.clone()
                        >
                            {labels.with_value(|labels| labels.trigger.clone())}
                        </DialogTrigger>
                    }
                })} <FolderPickerDialog state labels on_navigate on_select />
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
    let navigate = Callback::new(move |path: String| {
        query.set(String::new());
        on_navigate.run(path);
    });

    view! {
        <DialogModal
            title=labels.with_value(|labels| labels.title.clone())
            description=""
            size=DialogModalSize::Expanded
            close_label=labels.with_value(|labels| labels.close.clone())
            on_close=Callback::new(move |()| {
                query.set(String::new());
            })
        >
            <div class="ui-folder-picker">
                <p class="ui-folder-picker-description">
                    {labels.with_value(|labels| labels.description.clone())}
                </p>
                <div class="ui-folder-picker-tools">
                    <div class="ui-folder-picker-search">
                        <TextInput
                            value=query
                            on_input=Callback::new(move |value| query.set(value))
                            input_type=TextInputType::Search
                            aria_label=labels.with_value(|labels| labels.search.clone())
                            placeholder=labels
                                .with_value(|labels| labels.search_placeholder.clone())
                            test_id="folder-picker-search-input"
                            max_length=4096
                        />
                        <IconButton
                            aria_label=labels.with_value(|labels| labels.clear_search.clone())
                            test_id="folder-picker-search-clear"
                            disabled=Signal::derive(move || query.with(String::is_empty))
                            preserve_focus=true
                            on_click=Callback::new(move |()| query.set(String::new()))
                        >
                            <LucideIcon icon=icondata::LuX size=20 />
                        </IconButton>
                    </div>
                    <label class="ui-folder-picker-hidden-toggle">
                        <input
                            type="checkbox"
                            prop:checked=move || show_hidden.get()
                            on:change=move |event| {
                                show_hidden.set(event_target_checked(&event));
                            }
                        />
                        {move || t_string!(i18n, directory_picker.show_hidden)}
                    </label>
                </div>
                <div class="ui-folder-picker-results">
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
            </div>
            <DialogActions slot:actions>
                <FolderPickerSelection
                    state
                    label=labels.with_value(|labels| labels.choose.clone())
                    on_select=Callback::new(move |path| {
                        query.set(String::new());
                        on_select.run(path);
                        dialog.close();
                    })
                />
            </DialogActions>
        </DialogModal>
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
            <p
                class="ui-folder-picker-directory"
                aria-label=move || t_string!(i18n, directory_picker.destination)
                title=move || directory_path.get().unwrap_or_default()
                role="status"
            >
                {move || directory_path.get().unwrap_or_default()}
            </p>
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
        let show_hidden = show_hidden.get();
        directories.with_value(|directories| {
            directories
                .iter()
                .filter(|entry| {
                    (show_hidden || !entry.name.starts_with('.'))
                        && (query.is_empty() || entry.name.to_lowercase().contains(&query))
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
