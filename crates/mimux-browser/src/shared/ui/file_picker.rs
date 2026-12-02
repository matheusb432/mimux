use leptos::{html, prelude::*};

/// One pick's files in the order the browser listed them, holding at least one.
#[derive(Clone, Debug)]
pub struct FilePick<File = web_sys::File> {
    pub first: File,
    pub rest: Vec<File>,
}

impl<File> FilePick<File> {
    /// Splits `files` into a pick, absent when it holds none.
    pub fn from_files(files: impl IntoIterator<Item = File>) -> Option<Self> {
        let mut files = files.into_iter();
        let first = files.next()?;
        Some(Self {
            first,
            rest: files.collect(),
        })
    }

    #[must_use]
    pub fn map<Mapped>(self, mut map: impl FnMut(File) -> Mapped) -> FilePick<Mapped> {
        FilePick {
            first: map(self.first),
            rest: self.rest.into_iter().map(map).collect(),
        }
    }
}

/// Programmatic control for a hidden native picker of one or more files.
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

    /// Opens the native picker, resetting its value so the same files can be selected again.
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

/// Owns native multiple-file input mechanics without prescribing a visible trigger.
///
/// It sets no `accept` filter, which keeps iOS offering its photo library, camera, and Files, and
/// copies the picked files out of the input as the change arrives, since reopening the picker
/// resets the input's list.
#[component]
pub fn FilePicker(
    control: FilePickerControl,
    on_files: Callback<FilePick>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    view! {
        <input
            node_ref=control.input
            type="file"
            multiple
            class="ui-file-picker-input"
            data-testid=test_id
            prop:disabled=move || disabled.get()
            on:change=move |event| {
                let input = event_target::<web_sys::HtmlInputElement>(&event);
                let files = input
                    .files()
                    .map_or_else(
                        Vec::new,
                        |files| {
                            (0..files.length()).filter_map(|index| files.get(index)).collect()
                        },
                    );
                if let Some(pick) = FilePick::from_files(files) {
                    on_files.run(pick);
                }
            }
        />
    }
}

#[cfg(test)]
mod tests {
    use super::FilePick;

    #[test]
    fn pick_keeps_every_file_in_order_and_needs_one() {
        let pick = FilePick::from_files(["a", "b", "c"]).unwrap();
        assert_eq!((pick.first, pick.rest), ("a", vec!["b", "c"]));
        assert!(FilePick::<&str>::from_files([]).is_none());
    }
}
