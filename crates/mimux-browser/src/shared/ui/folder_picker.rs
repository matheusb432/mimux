//! Dialog-based folder selection built from the shared filesystem browser.

use leptos::prelude::*;

use super::{
    button::Button,
    dialog::{
        DialogActions, DialogActionsPresentation, DialogCloseButton, DialogRoot, DialogSheet,
        DialogSheetPresentation, DialogTrigger, DialogTriggerPresentation, use_dialog_control,
    },
    file_system_browser::{
        DirectoryBreadcrumbs, DirectoryDestination, FileSystemEntryRow, FileSystemRowKind,
        absolute_directory_breadcrumbs, join_directory_path,
    },
    status_state::{StatusState, StatusStateVariant},
};

/// User-facing copy supplied by the feature that hosts a [`FolderPicker`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderPickerLabels {
    pub trigger: String,
    pub title: String,
    pub description: String,
    pub choose: String,
    pub cancel: String,
    pub parent_directory: String,
    pub folder: String,
    pub empty: String,
    pub loading: String,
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
) -> impl IntoView {
    let labels = StoredValue::new(labels);
    let trigger_test_id = trigger_test_id.unwrap_or_else(|| "folder-picker-trigger".to_owned());

    view! {
        <DialogRoot>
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
    let labels_snapshot = labels.get_value();
    let title = StoredValue::new(labels_snapshot.title);
    let description = StoredValue::new(labels_snapshot.description);
    let choose_label = StoredValue::new(labels_snapshot.choose);
    let cancel_label = StoredValue::new(labels_snapshot.cancel);
    let loading_label = StoredValue::new(labels_snapshot.loading);
    let empty_label = StoredValue::new(labels_snapshot.empty);
    let parent_label = StoredValue::new(labels_snapshot.parent_directory);
    let folder_label = StoredValue::new(labels_snapshot.folder);
    let choose_disabled =
        Signal::derive(move || state.with(|state| !matches!(state, FolderPickerState::Ready(_))));

    view! {
        <DialogSheet
            title=title.get_value()
            description=description.get_value()
            presentation=DialogSheetPresentation::Floating
        >
            <div class="h-folder-picker-body min-h-0 flex-none overflow-y-auto px-4">
                {move || match state.get() {
                    FolderPickerState::Loading => {
                        view! {
                            <StatusState
                                message=loading_label.get_value()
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
                        let parent = directory.parent;
                        let directories = directory.directories;
                        view! {
                            <DirectoryBreadcrumbs
                                entries=absolute_directory_breadcrumbs(&directory.path)
                                on_navigate=Callback::new(move |destination| {
                                    if let DirectoryDestination::Directory(path) = destination {
                                        on_navigate.run(path);
                                    }
                                })
                            />
                            {parent
                                .map(|parent| {
                                    view! {
                                        <FileSystemEntryRow
                                            label=".."
                                            detail=parent_label.get_value()
                                            kind=FileSystemRowKind::ParentDirectory
                                            aria_label=parent_label.get_value()
                                            on_click=Callback::new(move |()| {
                                                on_navigate.run(parent.clone());
                                            })
                                        />
                                    }
                                })}
                            {directories
                                .is_empty()
                                .then(|| {
                                    view! {
                                        <StatusState
                                            message=empty_label.get_value()
                                            variant=StatusStateVariant::Empty
                                        />
                                    }
                                })}
                            <For
                                each=move || directories.clone()
                                key=|directory| directory.path.clone()
                                let:directory
                            >
                                {
                                    let path = directory.path;
                                    let label = directory.name;
                                    view! {
                                        <FileSystemEntryRow
                                            label=label.clone()
                                            detail=folder_label.get_value()
                                            kind=FileSystemRowKind::Directory
                                            aria_label=label
                                            on_click=Callback::new(move |()| {
                                                on_navigate.run(path.clone());
                                            })
                                        />
                                    }
                                }
                            </For>
                        }
                            .into_any()
                    }
                }}
            </div>
            <DialogActions presentation=DialogActionsPresentation::Sheet>
                <DialogCloseButton>{cancel_label.get_value()}</DialogCloseButton>
                <Button
                    disabled=choose_disabled
                    on_click=Callback::new(move |()| {
                        let path = state
                            .with_untracked(|state| match state {
                                FolderPickerState::Ready(directory) => Some(directory.path.clone()),
                                FolderPickerState::Loading | FolderPickerState::Error(_) => None,
                            });
                        if let Some(path) = path {
                            on_select.run(path);
                            dialog.close();
                        }
                    })
                >
                    {choose_label.get_value()}
                </Button>
            </DialogActions>
        </DialogSheet>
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
