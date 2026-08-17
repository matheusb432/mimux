use leptos::{html, prelude::*};

/// Programmatic control for a hidden native single-file picker.
#[derive(Clone, Copy)]
pub struct FilePickerControl {
    input: NodeRef<html::Input>,
}

impl FilePickerControl {
    /// Creates a picker control for one [`FilePicker`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            input: NodeRef::new(),
        }
    }

    /// Opens the native picker, resetting its value so the same file can be selected again.
    pub fn open(self) {
        if let Some(input) = self.input.get() {
            input.set_value("");
            input.click();
        }
    }
}

impl Default for FilePickerControl {
    fn default() -> Self {
        Self::new()
    }
}

/// Owns native single-file input mechanics without prescribing a visible trigger.
#[component]
pub fn FilePicker(
    control: FilePickerControl,
    on_file: Callback<web_sys::File>,
    #[prop(optional, into)] accept: Signal<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    view! {
        <input
            node_ref=control.input
            type="file"
            class="hidden"
            data-testid=test_id
            accept=move || accept.get()
            prop:disabled=move || disabled.get()
            on:change=move |event| {
                let input = event_target::<web_sys::HtmlInputElement>(&event);
                let file = input.files().and_then(|files| files.get(0));
                if let Some(file) = file {
                    on_file.run(file);
                }
            }
        />
    }
}
