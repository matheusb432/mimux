use holt_book::{story, variant};
use leptos::{html, prelude::*};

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
        search_placeholder: "Filter folders".to_owned(),
        clear_search: "Clear folder search".to_owned(),
        no_matches: "No folders match your search.".to_owned(),
    }
}

#[variant]
fn fills_text_input() -> AnyView {
    let selected_directory = RwSignal::new(String::new());
    let directory_input = NodeRef::<html::Input>::new();
    let picker_open = RwSignal::new(false);
    let current_directory = RwSignal::new("/home/developer".to_owned());
    let picker_state = Signal::derive(move || preview_directory(&current_directory.get()));

    view! {
        <ComponentPreview>
            <div class="form-story">
                <section class="form-story-card">
                    <h2 class="form-story-title">"Project location"</h2>
                    <p class="form-story-description">
                        "The picker reuses the Files browser's breadcrumbs and directory-row layout."
                    </p>

                    <div class="folder-story-field">
                        <label for="folder-picker-story-path" class="folder-story-label">
                            "Working directory"
                        </label>
                        <div
                            on:click=move |_| picker_open.set(true)
                            on:beforeinput=move |event| event.prevent_default()
                            on:paste=move |event: web_sys::ClipboardEvent| {
                                event.prevent_default();
                                if let Some(clipboard) = event.clipboard_data()
                                    && let Ok(path) = clipboard.get_data("text/plain")
                                {
                                    selected_directory.set(path.trim().to_owned());
                                }
                            }
                        >
                            <TextInput
                                id="folder-picker-story-path"
                                name="working_directory"
                                node_ref=directory_input
                                value=selected_directory
                                on_input=Callback::new(move |_| {
                                    if let Some(input) = directory_input.get_untracked() {
                                        input.set_value(&selected_directory.get_untracked());
                                    }
                                })
                                surface=TextInputSurface::Raised
                                input_mode="none"
                                autocomplete="off"
                                test_id="folder-picker-story-trigger"
                                placeholder="Tap to choose a folder or paste a path"
                                aria_label="Working directory"
                                on_keydown=Callback::new(move |event: leptos::ev::KeyboardEvent| {
                                    if event.key() == "Enter" {
                                        event.prevent_default();
                                        picker_open.set(true);
                                    }
                                })
                            />
                        </div>
                    </div>

                    <div class="folder-story-picker">
                        <FolderPicker
                            state=picker_state
                            labels=labels()
                            open=picker_open
                            on_navigate=Callback::new(move |path| current_directory.set(path))
                            on_select=Callback::new(move |path| selected_directory.set(path))
                        />
                    </div>

                    <p class="folder-story-status" aria-live="polite">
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
