use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use crate::{
    shared::ui::{
        card::Card,
        chevron::Chevron,
        dialog::{DialogRoot, use_dialog_control},
        disclosure::{use_disclosure_with_initial, use_presence},
        list_item_text::ListItemText,
        lucide_icon::LucideIcon,
        note::Note,
        settings_row::SettingsRow,
    },
    views::files::{
        sort_order_storage::FileSortOrderContext,
        ui::file_sort_dialog::{FileSortDialogContent, grouping_label, order_by_label},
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

    view! {
        <div class="settings-sort-setting">
            <Card>
                <div class="settings-sort-actions">
                    <SettingsRow
                        test_id=test_ids::FILE_SORT_ORDER.value()
                        aria_label=Signal::derive(move || {
                            t_string!(i18n, system_settings.file_sort_label).to_owned()
                        })
                        on_click=Callback::new(move |()| {
                            dialog.open_from_trigger(test_ids::FILE_SORT_ORDER.value().to_owned());
                        })
                    >
                        <ListItemText>
                            <span>{move || t_string!(i18n, system_settings.file_sort_label)}</span>
                            <span class="settings-sort-caption">
                                {move || {
                                    let order = context.order.get();
                                    format!(
                                        "{} / {}",
                                        grouping_label(i18n.get_locale(), order.grouping),
                                        order_by_label(i18n.get_locale(), order.by),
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
        <FileSortDialogContent />
    }
}

#[component]
fn FileSortTooltip() -> impl IntoView {
    let i18n = use_i18n();
    let disclosure = use_disclosure_with_initial(false);
    let hovered = RwSignal::new(false);
    let focused = RwSignal::new(false);
    let visible = move || disclosure.is_open() || hovered.get() || focused.get();
    let menu_present = use_presence(visible);

    view! {
        <div node_ref=disclosure.container_ref() class="settings-sort-disclosure">
            <button
                node_ref=disclosure.trigger_ref()
                type="button"
                class="settings-sort-tooltip-trigger"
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
            <Show when=move || menu_present.get()>
                <div
                    inert=move || !visible()
                    id="file-sort-tooltip"
                    role="tooltip"
                    class="settings-sort-tooltip"
                    on:pointerenter=move |_| hovered.set(true)
                    on:pointerleave=move |_| hovered.set(false)
                >
                    {move || t_string!(i18n, system_settings.file_sort_tooltip)}
                </div>
            </Show>
        </div>
    }
}
