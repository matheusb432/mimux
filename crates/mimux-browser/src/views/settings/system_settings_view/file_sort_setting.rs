use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_ui_contracts::test_ids;

use crate::{
    entities::files::{
        sort_order::{FileGrouping, FileNameOrder, FileSortOrder},
        sort_order_storage::FileSortOrderContext,
    },
    shared::ui::{
        button::Button,
        card::Card,
        chevron::Chevron,
        dialog::{DialogActions, DialogCloseButton, DialogModal, DialogRoot, use_dialog_control},
        disclosure::use_disclosure_with_initial,
        field_label::FieldLabel,
        file_icon::{FileIcon, FileIconKind},
        list_item_text::ListItemText,
        lucide_icon::LucideIcon,
        note::Note,
        select::{Select, SelectOption},
        settings_row::SettingsRow,
    },
};

#[component]
pub(super) fn FileSortSetting() -> impl IntoView {
    view! {
        <DialogRoot>
            <FileSortSettingContent />
        </DialogRoot>
    }
}

#[component]
fn FileSortSettingContent() -> impl IntoView {
    let i18n = use_i18n();
    let context = expect_context::<FileSortOrderContext>();
    let dialog = use_dialog_control();
    let draft = RwSignal::new(FileSortOrder::default());

    view! {
        <div class="relative">
            <Card>
                <div class="flex items-center pr-1">
                    <SettingsRow
                        test_id=test_ids::FILE_SORT_ORDER.value()
                        aria_label=Signal::derive(move || {
                            t_string!(i18n, system_settings.file_sort_label).to_owned()
                        })
                        on_click=Callback::new(move |()| {
                            draft.set(context.order.get_untracked());
                            dialog.open_from_trigger(test_ids::FILE_SORT_ORDER.value().to_owned());
                        })
                    >
                        <ListItemText>
                            <span>{move || t_string!(i18n, system_settings.file_sort_label)}</span>
                            <span class="text-xs text-dim">
                                {move || {
                                    let order = context.order.get();
                                    format!(
                                        "{} / {}",
                                        grouping_label(i18n.get_locale(), order.grouping),
                                        name_order_label(i18n.get_locale(), order.names),
                                    )
                                }}
                            </span>
                        </ListItemText>
                        <Chevron />
                    </SettingsRow>
                    <FileSortTooltip />
                </div>
            </Card>
        </div>
        <Show when=move || context.persistence_failed.get()>
            <Note>{move || t_string!(i18n, system_settings.file_sort_persistence_failed)}</Note>
        </Show>
        {move || {
            view! {
                <DialogModal
                    title=t_string!(i18n, system_settings.file_sort_label)
                    description=t_string!(i18n, system_settings.file_sort_description)
                >
                    <FileSortEditor draft />
                    <DialogActions>
                        <DialogCloseButton>
                            {move || t_string!(i18n, common.cancel)}
                        </DialogCloseButton>
                        <Button on_click=Callback::new(move |()| {
                            context.save.run(draft.get_untracked());
                            dialog.close();
                        })>{move || t_string!(i18n, common.apply)}</Button>
                    </DialogActions>
                </DialogModal>
            }
        }}
    }
}

#[component]
fn FileSortTooltip() -> impl IntoView {
    let i18n = use_i18n();
    let disclosure = use_disclosure_with_initial(false);
    let hovered = RwSignal::new(false);
    let focused = RwSignal::new(false);
    let visible = move || disclosure.is_open() || hovered.get() || focused.get();

    view! {
        <div node_ref=disclosure.container_ref() class="contents">
            <button
                node_ref=disclosure.trigger_ref()
                type="button"
                class="grid h-touch-target w-touch-target shrink-0 cursor-pointer place-items-center rounded-full text-dim hover:bg-surface2 active:bg-surface2 focus-visible:outline-2 focus-visible:outline-accent"
                aria-label=move || t_string!(i18n, system_settings.file_sort_help)
                aria-describedby="file-sort-tooltip"
                on:pointerenter=move |event| {
                    if event.pointer_type() == "mouse" {
                        hovered.set(true);
                    }
                }
                on:pointerleave=move |_| hovered.set(false)
                on:focus=move |_| focused.set(true)
                on:blur=move |_| {
                    focused.set(false);
                    disclosure.close();
                }
                on:click=move |_| disclosure.toggle()
                on:keydown=move |event| {
                    if event.key() == "Escape" && visible() {
                        event.prevent_default();
                        event.stop_propagation();
                        disclosure.close();
                        hovered.set(false);
                        focused.set(false);
                    }
                }
            >
                <LucideIcon icon=icondata::LuInfo size=18 />
            </button>
            <Show when=visible>
                <div
                    id="file-sort-tooltip"
                    role="tooltip"
                    class="absolute right-0 top-full z-10 max-w-full rounded-lg border border-line bg-surface2 px-3 py-2 text-xs text-text shadow-dialog"
                    on:pointerenter=move |_| hovered.set(true)
                    on:pointerleave=move |_| hovered.set(false)
                >
                    {move || t_string!(i18n, system_settings.file_sort_tooltip)}
                </div>
            </Show>
        </div>
    }
}

#[component]
fn FileSortEditor(draft: RwSignal<FileSortOrder>) -> impl IntoView {
    let i18n = use_i18n();
    let grouping_options = Signal::derive(move || {
        vec![
            SelectOption::new(
                "folders",
                grouping_label(i18n.get_locale(), FileGrouping::FoldersFirst),
                false,
            ),
            SelectOption::new(
                "files",
                grouping_label(i18n.get_locale(), FileGrouping::FilesFirst),
                false,
            ),
        ]
    });
    let name_options = Signal::derive(move || {
        vec![
            SelectOption::new(
                "server",
                name_order_label(i18n.get_locale(), FileNameOrder::Server),
                false,
            ),
            SelectOption::new(
                "natural",
                name_order_label(i18n.get_locale(), FileNameOrder::Natural),
                false,
            ),
        ]
    });

    view! {
        <div class="mb-4 max-h-[55dvh] space-y-3 overflow-y-auto">
            <div class="space-y-1">
                <FieldLabel
                    for_id="file-sort-grouping"
                    label=Signal::derive(move || {
                        t_string!(i18n, system_settings.file_sort_grouping).to_owned()
                    })
                />
                <Select
                    id="file-sort-grouping"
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
            <div class="space-y-1">
                <FieldLabel
                    for_id="file-sort-names"
                    label=Signal::derive(move || {
                        t_string!(i18n, system_settings.file_sort_names).to_owned()
                    })
                />
                <Select
                    id="file-sort-names"
                    options=name_options
                    aria_label=Signal::derive(move || {
                        t_string!(i18n, system_settings.file_sort_names).to_owned()
                    })
                    selected_value=Signal::derive(move || {
                        match draft.get().names {
                            FileNameOrder::Server => "server",
                            FileNameOrder::Natural => "natural",
                        }
                            .to_owned()
                    })
                    on_change=Callback::new(move |value: String| {
                        let names = match value.as_str() {
                            "server" => FileNameOrder::Server,
                            "natural" => FileNameOrder::Natural,
                            _ => return,
                        };
                        draft.update(|order| order.names = names);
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
            (format!("{folder}1"), true),
            (format!("{folder}10"), true),
            (format!("{folder}2"), true),
            (format!("{file}1.txt"), false),
            (format!("{file}10.txt"), false),
            (format!("{file}2.txt"), false),
        ];
        order.get().sort(&mut entries, |(name, directory)| {
            (name.as_str(), *directory)
        });
        entries
    });

    view! {
        <section aria-label=move || t_string!(i18n, system_settings.file_sort_preview)>
            <p class="mb-1 text-xs font-semibold text-dim">
                {move || t_string!(i18n, system_settings.file_sort_preview)}
            </p>
            <ol
                aria-label=move || t_string!(i18n, system_settings.file_sort_preview)
                class="divide-y divide-line"
            >
                <For
                    each=move || entries.get()
                    key=|(name, directory)| (name.clone(), *directory)
                    let:entry
                >
                    <li class="flex items-center gap-3 py-1.5 text-sm">
                        <FileIcon
                            label=entry.0.clone()
                            kind=if entry.1 { FileIconKind::Folder } else { FileIconKind::File }
                            size=18
                        />
                        <span class="truncate font-mono">{entry.0}</span>
                    </li>
                </For>
            </ol>
        </section>
    }
}

fn grouping_label(locale: Locale, grouping: FileGrouping) -> String {
    match grouping {
        FileGrouping::FoldersFirst => td_string!(locale, system_settings.file_sort_folders_first),
        FileGrouping::FilesFirst => td_string!(locale, system_settings.file_sort_files_first),
    }
    .to_owned()
}

fn name_order_label(locale: Locale, order: FileNameOrder) -> String {
    match order {
        FileNameOrder::Server => td_string!(locale, system_settings.file_sort_server),
        FileNameOrder::Natural => td_string!(locale, system_settings.file_sort_natural),
    }
    .to_owned()
}
