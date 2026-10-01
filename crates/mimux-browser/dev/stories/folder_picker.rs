use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    preview::ComponentPreview,
    shared::ui::{
        folder_picker::{
            FolderPicker, FolderPickerDirectory, FolderPickerLabels, FolderPickerState,
        },
        text_input::{TextInput, TextInputSurface},
    },
};

fn preview_directory(path: &str) -> FolderPickerState {
    let directory = match path {
        "/" => FolderPickerDirectory::new("/", None, ["home", "srv"]),
        "/home" => FolderPickerDirectory::new("/home", Some("/".to_owned()), ["developer"]),
        "/home/developer" => FolderPickerDirectory::new(
            "/home/developer",
            Some("/home".to_owned()),
            ["projects", "tools"],
        ),
        "/home/developer/projects" => FolderPickerDirectory::new(
            "/home/developer/projects",
            Some("/home/developer".to_owned()),
            ["mimux", "cellar-notes"],
        ),
        "/home/developer/projects/mimux" => FolderPickerDirectory::new(
            "/home/developer/projects/mimux",
            Some("/home/developer/projects".to_owned()),
            ["crates", "docs"],
        ),
        "/home/developer/projects/mimux/crates" => FolderPickerDirectory::new(
            "/home/developer/projects/mimux/crates",
            Some("/home/developer/projects/mimux".to_owned()),
            ["mimux-browser", "mimux-server"],
        ),
        "/home/developer/projects/mimux/docs" => FolderPickerDirectory::new(
            "/home/developer/projects/mimux/docs",
            Some("/home/developer/projects/mimux".to_owned()),
            std::iter::empty::<&str>(),
        ),
        "/home/developer/projects/cellar-notes" => FolderPickerDirectory::new(
            "/home/developer/projects/cellar-notes",
            Some("/home/developer/projects".to_owned()),
            ["crates", "docs"],
        ),
        "/home/developer/projects" => FolderPickerDirectory::new(
            "/home/developer/projects",
            Some("/home/developer".to_owned()),
            ["loom", "pwf"],
        ),
        "/srv" => FolderPickerDirectory::new("/srv", Some("/".to_owned()), ["projects"]),
        _ => return FolderPickerState::Error(format!("Could not open {path}.")),
    };
    FolderPickerState::Ready(directory)
}

fn labels() -> FolderPickerLabels {
    FolderPickerLabels {
        trigger: "Browse folders".to_owned(),
        title: "Choose a project folder".to_owned(),
        description: "Open a directory, then choose it as the project location.".to_owned(),
        choose: "Choose this folder".to_owned(),
        close: "Close".to_owned(),
        parent_directory: "Back to parent folder".to_owned(),
        folder: "Folder".to_owned(),
        empty: "This folder has no child directories.".to_owned(),
        loading: "Loading folders...".to_owned(),
        search: "Search folders".to_owned(),
        search_placeholder: "Filter folders or enter an absolute path".to_owned(),
        close_search: "Close folder search".to_owned(),
        no_matches: "No folders match your search.".to_owned(),
    }
}

#[variant]
fn fills_text_input() -> AnyView {
    let selected_directory = RwSignal::new(String::new());
    let current_directory = RwSignal::new("/home/developer".to_owned());
    let picker_state = Signal::derive(move || preview_directory(&current_directory.get()));

    view! {
        <ComponentPreview>
            <div class="w-full max-w-sm p-4">
                <section class="rounded-2xl border border-line bg-surface/60 p-4">
                    <h2 class="text-base font-bold text-text">"Project location"</h2>
                    <p class="mt-1 text-xs leading-relaxed text-dim">
                        "The picker reuses the Files browser's breadcrumbs and directory-row layout."
                    </p>

                    <div class="mt-4">
                        <label
                            for="folder-picker-story-path"
                            class="mb-1.5 block text-sm font-semibold text-text"
                        >
                            "Working directory"
                        </label>
                        <TextInput
                            id="folder-picker-story-path"
                            name="working_directory"
                            value=selected_directory
                            on_input=Callback::new(move |value| selected_directory.set(value))
                            surface=TextInputSurface::Raised
                            placeholder="Choose or enter a folder"
                            aria_label="Working directory"
                        />
                    </div>

                    <div class="mt-3">
                        <FolderPicker
                            state=picker_state
                            labels=labels()
                            trigger_test_id="folder-picker-story-trigger"
                            on_navigate=Callback::new(move |path| current_directory.set(path))
                            on_select=Callback::new(move |path| selected_directory.set(path))
                        />
                    </div>

                    <p class="mx-1 mt-3 text-xs text-faint" aria-live="polite">
                        {move || {
                            let directory = selected_directory.get();
                            if directory.is_empty() {
                                "No folder selected yet.".to_owned()
                            } else {
                                format!("Selected folder: {directory}")
                            }
                        }}
                    </p>
                </section>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

/// Dialog folder picker that writes the selected directory into a shared text input.
#[story(id = "folder-picker", name = "Folder Picker")]
const FOLDER_PICKER: () = &[fills_text_input];
