use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;
use mimux_models::{
    ProjectQuickReadMode, VIEWABLE_FILE_EXTENSIONS_MAX, ViewableFileExtension,
    ViewableFileExtensions,
};

use crate::shared::ui::{
    badge::{Badge, BadgeTone},
    button::{Button, ButtonSize, ButtonVariant},
    checkbox::Checkbox,
    disclosure::use_disclosure_with_initial,
    field_label::FieldLabel,
    lucide_icon::LucideIcon,
    select::{Select, SelectOption},
    selection_list::SelectionList,
    text_input::{TextInput, TextInputType},
};

const COMMON_EXTENSIONS: &[&str] = &[
    "c", "cfg", "conf", "cpp", "cs", "css", "csv", "d.ts", "go", "h", "hpp", "html", "ini", "java",
    "js", "json", "jsx", "kt", "log", "lua", "md", "mdx", "nix", "php", "py", "rb", "rs", "sh",
    "sql", "svg", "swift", "toml", "ts", "tsx", "txt", "xml", "yaml", "yml", "zig",
];

#[component]
pub(super) fn QuickReadField(
    mode: RwSignal<ProjectQuickReadMode>,
    extensions: RwSignal<ViewableFileExtensions>,
    disabled: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <fieldset class="project-quick-read-field" disabled=move || disabled.get()>
            <FieldLabel
                for_id="project-quick-read-mode"
                label=t_string!(i18n, project_form.quick_read.label)
            />
            <Select
                id="project-quick-read-mode"
                aria_label=t_string!(i18n, project_form.quick_read.label)
                disabled
                options=Signal::derive(move || {
                    vec![
                        SelectOption::new(
                            "all",
                            t_string!(i18n, project_form.quick_read.all),
                            false,
                        ),
                        SelectOption::new(
                            "include",
                            t_string!(i18n, project_form.quick_read.include),
                            false,
                        ),
                        SelectOption::new(
                            "exclude",
                            t_string!(i18n, project_form.quick_read.exclude),
                            false,
                        ),
                        SelectOption::new(
                            "disabled",
                            t_string!(i18n, project_form.quick_read.disabled),
                            false,
                        ),
                    ]
                })
                selected_value=Signal::derive(move || mode.get().as_str().to_owned())
                on_change=Callback::new(move |value: String| {
                    if let Ok(value) = ProjectQuickReadMode::try_from(value.as_str()) {
                        mode.set(value);
                    }
                })
            />
            <p class="project-quick-read-hint" aria-live="polite">
                {move || match mode.get() {
                    ProjectQuickReadMode::All => t_string!(i18n, project_form.quick_read.all_hint),
                    ProjectQuickReadMode::Include => {
                        t_string!(i18n, project_form.quick_read.include_hint)
                    }
                    ProjectQuickReadMode::Exclude => {
                        t_string!(i18n, project_form.quick_read.exclude_hint)
                    }
                    ProjectQuickReadMode::Disabled => {
                        t_string!(i18n, project_form.quick_read.disabled_hint)
                    }
                }}
            </p>
            <Show when=move || {
                matches!(mode.get(), ProjectQuickReadMode::Include | ProjectQuickReadMode::Exclude)
            }>
                <ExtensionPicker extensions disabled />
            </Show>
            <p class="project-quick-read-note">
                {t_string!(i18n, project_form.quick_read.project_hint)}
            </p>
        </fieldset>
    }
}

#[component]
fn ExtensionPicker(
    extensions: RwSignal<ViewableFileExtensions>,
    disabled: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let disclosure = use_disclosure_with_initial(false);
    view! {
        <div
            class="project-quick-read-field"
            node_ref=disclosure.container_ref()
            on:keydown=move |event| disclosure.close_on_escape(&event)
        >
            <div class="project-extension-picker-actions">
                <Button
                    variant=ButtonVariant::Secondary
                    node_ref=disclosure.trigger_ref()
                    disabled
                    aria_controls="project-quick-read-extensions"
                    aria_expanded=Signal::derive(move || disclosure.is_open())
                    on_click=Callback::new(move |()| disclosure.toggle())
                >
                    <LucideIcon icon=icondata::LuListFilter size=18 />
                    {t_string!(i18n, project_form.quick_read.choose_extensions)}
                    <Badge tone=BadgeTone::Accent>
                        {move || extensions.with(|extensions| extensions.as_slice().len())}
                    </Badge>
                    <LucideIcon icon=icondata::LuChevronDown size=16 />
                </Button>
                <Show when=move || extensions.with(|extensions| !extensions.as_slice().is_empty())>
                    <Button
                        variant=ButtonVariant::Ghost
                        size=ButtonSize::Compact
                        disabled
                        on_click=Callback::new(move |()| {
                            if let Ok(empty) = ViewableFileExtensions::try_new(
                                Vec::<String>::new(),
                            ) {
                                extensions.set(empty);
                            }
                        })
                    >
                        {t_string!(i18n, project_form.quick_read.clear)}
                    </Button>
                </Show>
            </div>
            <SelectedExtensions extensions disabled />
            <Show when=move || disclosure.is_open()>
                <ExtensionOptions
                    extensions
                    disabled
                    close=Callback::new(move |()| disclosure.close_and_focus_trigger())
                />
            </Show>
        </div>
    }
}

#[component]
fn SelectedExtensions(
    extensions: RwSignal<ViewableFileExtensions>,
    disabled: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div
            class="project-selected-extensions"
            aria-label=t_string!(i18n, project_form.quick_read.selected)
        >
            <For
                each=move || {
                    extensions
                        .with(|extensions| {
                            extensions
                                .as_slice()
                                .iter()
                                .map(ToString::to_string)
                                .collect::<Vec<_>>()
                        })
                }
                key=Clone::clone
                children=move |extension| {
                    let selected = extension.clone();
                    view! {
                        <Button
                            variant=ButtonVariant::AccentSubtle
                            size=ButtonSize::Compact
                            disabled
                            aria_label=td_string!(
                                i18n.get_locale(), project_form.quick_read.remove, extension=format!(".{extension}")
                            )
                            on_click=Callback::new(move |()| select_extension(
                                extensions,
                                &selected,
                                false,
                            ))
                        >
                            {format!(".{extension}")}
                            <LucideIcon icon=icondata::LuX size=14 />
                        </Button>
                    }
                }
            />
        </div>
    }
}

#[component]
fn ExtensionOptions(
    extensions: RwSignal<ViewableFileExtensions>,
    disabled: Signal<bool>,
    close: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let query = RwSignal::new(String::new());
    let normalized_query = Memo::new(move |_| ViewableFileExtension::try_new(query.get()));
    let options = Memo::new(move |_| {
        let query = query
            .get()
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase();
        let mut options: Vec<String> = COMMON_EXTENSIONS
            .iter()
            .map(|extension| (*extension).to_owned())
            .collect();
        extensions
            .with(|selected| options.extend(selected.as_slice().iter().map(ToString::to_string)));
        options.sort_unstable();
        options.dedup();
        options.retain(|extension| extension.contains(&query));
        options
    });
    let can_add = Signal::derive(move || {
        normalized_query.with(|query| {
            query.as_ref().is_ok_and(|extension| {
                !options.with(|options| options.iter().any(|option| option == extension.as_str()))
            })
        })
    });
    let full = Signal::derive(move || {
        extensions.with(|extensions| extensions.as_slice().len() >= VIEWABLE_FILE_EXTENSIONS_MAX)
    });
    let error = Signal::derive(move || {
        (!query.with(|query| query.trim().is_empty()) && normalized_query.get().is_err())
            .then(|| t_string!(i18n, project_form.quick_read.invalid_extension).to_owned())
    });
    view! {
        <div id="project-quick-read-extensions" class="project-extension-options">
            <TextInput
                id="project-quick-read-search"
                value=query
                input_type=TextInputType::Search
                disabled
                error
                max_length=64
                placeholder=t_string!(i18n, project_form.quick_read.search_placeholder)
                aria_label=t_string!(i18n, project_form.quick_read.search)
                on_input=Callback::new(move |value| query.set(value))
                on_keydown=Callback::new(move |event: web_sys::KeyboardEvent| {
                    if event.key() == "Enter" {
                        event.prevent_default();
                    }
                })
            />
            <div class="project-extension-options-list">
                <SelectionList>
                    <For
                        each=move || options.get()
                        key=Clone::clone
                        children=move |extension| {
                            let selected = extension.clone();
                            let checked = Signal::derive(move || {
                                extensions
                                    .with(|extensions| {
                                        extensions
                                            .as_slice()
                                            .iter()
                                            .any(|value| value.as_str() == selected)
                                    })
                            });
                            let option = extension.clone();
                            view! {
                                <Checkbox
                                    checked
                                    disabled=Signal::derive(move || {
                                        disabled.get() || (full.get() && !checked.get())
                                    })
                                    aria_label=format!(".{extension}")
                                    on_change=Callback::new(move |checked| select_extension(
                                        extensions,
                                        &option,
                                        checked,
                                    ))
                                >
                                    <span class="project-extension-option-label">
                                        {format!(".{extension}")}
                                    </span>
                                </Checkbox>
                            }
                        }
                    />
                    <Show when=move || options.with(Vec::is_empty)>
                        <p class="project-extension-options-empty">
                            {t_string!(i18n, project_form.quick_read.no_matches)}
                        </p>
                    </Show>
                </SelectionList>
            </div>
            <Show when=move || can_add.get()>
                <Button
                    variant=ButtonVariant::Secondary
                    disabled=Signal::derive(move || disabled.get() || full.get())
                    on_click=Callback::new(move |()| {
                        if let Ok(extension) = normalized_query.get_untracked() {
                            select_extension(extensions, extension.as_str(), true);
                            query.set(String::new());
                        }
                    })
                >
                    <LucideIcon icon=icondata::LuPlus size=16 />
                    {move || {
                        td_string!(
                            i18n.get_locale(), project_form.quick_read.add,
                                extension=normalized_query.get().map(|extension| format!(".{extension}")).unwrap_or_default()
                        )
                    }}
                </Button>
            </Show>
            <p class="project-quick-read-hint" aria-live="polite">
                {move || {
                    if full.get() {
                        t_string!(i18n, project_form.quick_read.limit)
                    } else {
                        t_string!(i18n, project_form.quick_read.extension_hint)
                    }
                }}
            </p>
            <Button
                variant=ButtonVariant::Ghost
                disabled
                on_click=Callback::new(move |()| close.run(()))
            >
                {t_string!(i18n, common.close)}
            </Button>
        </div>
    }
}

fn select_extension(extensions: RwSignal<ViewableFileExtensions>, extension: &str, selected: bool) {
    let mut values = extensions.with_untracked(|extensions| {
        extensions
            .as_slice()
            .iter()
            .map(ToString::to_string)
            .filter(|value| value != extension)
            .collect::<Vec<_>>()
    });
    if selected {
        values.push(extension.to_owned());
    }
    if let Ok(next) = ViewableFileExtensions::try_new(values) {
        extensions.set(next);
    }
}
