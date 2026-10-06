use std::sync::atomic::{AtomicUsize, Ordering};

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};

use crate::{
    shared::ui::{
        dialog::{DialogActions, DialogModal, DialogRoot, use_dialog_control},
        field_label::FieldLabel,
        file_icon::{FileIcon, FileIconKind},
        icon_button::{IconButton, IconButtonVariant},
        lucide_icon::LucideIcon,
        note::Note,
        select::{Select, SelectOption},
    },
    views::files::{
        sort_order::{FileGrouping, FileOrderBy, FileSortOrder},
        sort_order_storage::FileSortOrderContext,
    },
};

static FILE_SORT_EDITOR_ID: AtomicUsize = AtomicUsize::new(0);

#[component]
pub(crate) fn FileSortDialog(
    open: RwSignal<bool>,
    #[prop(optional_no_strip)] on_close: Option<Callback<()>>,
) -> impl IntoView {
    view! {
        <DialogRoot open>
            <FileSortDialogContent on_close />
        </DialogRoot>
    }
}

#[component]
pub(crate) fn FileSortDialogContent(
    #[prop(optional_no_strip)] on_close: Option<Callback<()>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let context = expect_context::<FileSortOrderContext>();
    let dialog = use_dialog_control();
    let draft = RwSignal::new(FileSortOrder::default());
    Effect::new(move |_| {
        if dialog.is_open() {
            draft.set(context.order.get_untracked());
        }
    });

    move || {
        view! {
            <DialogModal
                close_label=t_string!(i18n, common.close)
                title=t_string!(i18n, system_settings.file_sort_label)
                description=t_string!(i18n, system_settings.file_sort_description)
                on_close=Callback::new(move |()| {
                    if let Some(on_close) = on_close {
                        on_close.run(());
                    }
                })
            >
                <FileSortEditor draft />
                <Show when=move || context.persistence_failed.get()>
                    <Note>
                        {move || t_string!(i18n, system_settings.file_sort_persistence_failed)}
                    </Note>
                </Show>
                <DialogActions slot:actions>
                    <IconButton
                        variant=IconButtonVariant::Primary
                        aria_label_signal=Signal::derive(move || t_string!(i18n, common.apply))
                        on_click=Callback::new(move |()| {
                            context.save.run(draft.get_untracked());
                            dialog.close();
                        })
                    >
                        <LucideIcon icon=icondata::LuCheck size=24 />
                    </IconButton>
                </DialogActions>
            </DialogModal>
        }
    }
}

#[component]
fn FileSortEditor(draft: RwSignal<FileSortOrder>) -> impl IntoView {
    let i18n = use_i18n();
    let editor_id = FILE_SORT_EDITOR_ID.fetch_add(1, Ordering::Relaxed);
    let grouping_id = format!("file-sort-{editor_id}-grouping");
    let order_by_id = format!("file-sort-{editor_id}-by");
    let grouping_options = Signal::derive(move || {
        [FileGrouping::FoldersFirst, FileGrouping::FilesFirst]
            .map(|grouping| {
                SelectOption::new(
                    match grouping {
                        FileGrouping::FoldersFirst => "folders",
                        FileGrouping::FilesFirst => "files",
                    },
                    grouping_label(i18n.get_locale(), grouping),
                    false,
                )
            })
            .to_vec()
    });
    let order_by_options = Signal::derive(move || {
        FileOrderBy::ALL
            .map(|by| {
                SelectOption::new(
                    by.storage_value(),
                    order_by_label(i18n.get_locale(), by),
                    false,
                )
            })
            .to_vec()
    });

    view! {
        <div class="settings-sort-editor files-sort-editor">
            <div class="files-sort-field">
                <FieldLabel
                    for_id=grouping_id.clone()
                    label=Signal::derive(move || {
                        t_string!(i18n, system_settings.file_sort_grouping).to_owned()
                    })
                />
                <Select
                    id=grouping_id
                    options=grouping_options
                    aria_label=Signal::derive(move || {
                        t_string!(i18n, system_settings.file_sort_grouping).to_owned()
                    })
                    selected_value=Signal::derive(move || {
                        match draft.get().grouping {
                            FileGrouping::FoldersFirst => "folders",
                            FileGrouping::FilesFirst => "files",
                        }
                            .to_owned()
                    })
                    on_change=Callback::new(move |value: String| {
                        let grouping = match value.as_str() {
                            "folders" => FileGrouping::FoldersFirst,
                            "files" => FileGrouping::FilesFirst,
                            _ => return,
                        };
                        draft.update(|order| order.grouping = grouping);
                    })
                />
            </div>
            <div class="files-sort-field">
                <FieldLabel
                    for_id=order_by_id.clone()
                    label=Signal::derive(move || {
                        t_string!(i18n, system_settings.file_sort_by).to_owned()
                    })
                />
                <Select
                    id=order_by_id
                    options=order_by_options
                    aria_label=Signal::derive(move || {
                        t_string!(i18n, system_settings.file_sort_by).to_owned()
                    })
                    selected_value=Signal::derive(move || {
                        draft.get().by.storage_value().to_owned()
                    })
                    on_change=Callback::new(move |value: String| {
                        if let Some(by) = FileOrderBy::from_storage(&value) {
                            draft.update(|order| order.by = by);
                        }
                    })
                />
            </div>
            <FileSortPreview order=draft.into() />
        </div>
    }
}

#[component]
fn FileSortPreview(order: Signal<FileSortOrder>) -> impl IntoView {
    let i18n = use_i18n();
    let entries = Memo::new(move |_| {
        let folder = t_string!(i18n, system_settings.file_sort_example_folder);
        let file = t_string!(i18n, system_settings.file_sort_example_file);
        let mut entries = vec![
            (format!("{folder}1"), true, 1_u64),
            (format!("{folder}10"), true, 10),
            (format!("{folder}2"), true, 2),
            (format!("{file}1.txt"), false, 1),
            (format!("{file}10.txt"), false, 10),
            (format!("{file}2.txt"), false, 2),
        ];
        order
            .get()
            .sort(&mut entries, |(name, directory, days_ago)| {
                (name.as_str(), *directory, Some(10 - days_ago))
            });
        entries
    });

    view! {
        <section aria-label=move || t_string!(i18n, system_settings.file_sort_preview)>
            <p class="files-sort-preview-label">
                {move || t_string!(i18n, system_settings.file_sort_preview)}
            </p>
            <ol
                aria-label=move || t_string!(i18n, system_settings.file_sort_preview)
                class="files-sort-preview"
            >
                <For
                    each=move || entries.get()
                    key=|(name, directory, _)| (name.clone(), *directory)
                    let:entry
                >
                    <li class="files-sort-preview-row">
                        <FileIcon
                            label=entry.0.clone()
                            kind=if entry.1 { FileIconKind::Folder } else { FileIconKind::File }
                            size=18
                        />
                        <span class="files-sort-preview-name">{entry.0}</span>
                        <Show when=move || {
                            matches!(
                                order.get().by,
                                FileOrderBy::ModifiedNewest | FileOrderBy::ModifiedOldest
                            )
                        }>
                            <span class="files-sort-preview-date">
                                {move || t_string!(i18n, files.modified_days, count = entry.2)}
                            </span>
                        </Show>
                    </li>
                </For>
            </ol>
        </section>
    }
}

pub(crate) fn grouping_label(locale: Locale, grouping: FileGrouping) -> String {
    match grouping {
        FileGrouping::FoldersFirst => td_string!(locale, system_settings.file_sort_folders_first),
        FileGrouping::FilesFirst => td_string!(locale, system_settings.file_sort_files_first),
    }
    .to_owned()
}

pub(crate) fn order_by_label(locale: Locale, by: FileOrderBy) -> String {
    match by {
        FileOrderBy::Server => td_string!(locale, system_settings.file_sort_server),
        FileOrderBy::Natural => td_string!(locale, system_settings.file_sort_natural),
        FileOrderBy::NameAscending => td_string!(locale, system_settings.file_sort_name_ascending),
        FileOrderBy::NameDescending => {
            td_string!(locale, system_settings.file_sort_name_descending)
        }
        FileOrderBy::ModifiedNewest => {
            td_string!(locale, system_settings.file_sort_modified_newest)
        }
        FileOrderBy::ModifiedOldest => {
            td_string!(locale, system_settings.file_sort_modified_oldest)
        }
    }
    .to_owned()
}
