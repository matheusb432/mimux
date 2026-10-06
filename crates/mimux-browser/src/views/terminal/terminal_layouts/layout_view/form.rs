use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{
    CmdPaletteMenuId,
    rgb_color::RgbColor,
    terminal_controls::{TerminalControls, TerminalControlsId},
    terminal_keybar::TerminalKeybarId,
    terminal_layout::{TerminalLayoutConfiguration, TerminalLayoutIcon, TerminalLayoutTitle},
};

use super::EditorTab;
use crate::{
    shared::ui::{
        badge::{Badge, BadgeTone},
        color_picker::ColorPicker,
        eyebrow::Eyebrow,
        field_label::FieldLabel,
        icon_picker::{IconPicker, IconPickerOption},
        lucide_icon::LucideIcon,
        select::{Select, SelectOption},
        text_input::TextInput,
    },
    views::{
        projects::project_icon_catalog::{PROJECT_ICON_OPTIONS, project_icon_option},
        terminal::terminal_layouts::api::{use_root_menus, use_terminal_keybars},
    },
};

#[derive(Clone, Copy)]
pub(super) struct LayoutFormState {
    pub(super) saved: RwSignal<Option<TerminalLayoutConfiguration>>,
    title: RwSignal<String>,
    icon: RwSignal<TerminalLayoutIcon>,
    color: RwSignal<RgbColor>,
    menu: RwSignal<Option<CmdPaletteMenuId>>,
    keybar: RwSignal<Option<TerminalKeybarId>>,
    controls: RwSignal<Option<TerminalControlsId>>,
    initial_controls: RwSignal<Option<TerminalControlsId>>,
}
impl LayoutFormState {
    pub(super) fn new(configuration: Option<TerminalLayoutConfiguration>) -> Self {
        Self {
            title: RwSignal::new(
                configuration
                    .as_ref()
                    .map(|value| value.title().to_string())
                    .unwrap_or_default(),
            ),
            icon: RwSignal::new(
                configuration
                    .as_ref()
                    .map_or_else(TerminalLayoutIcon::default, |value| value.icon().clone()),
            ),
            color: RwSignal::new(configuration.as_ref().map_or(
                RgbColor::from_rgb(244, 119, 0),
                TerminalLayoutConfiguration::color,
            )),
            menu: RwSignal::new(
                configuration
                    .as_ref()
                    .map(TerminalLayoutConfiguration::menu_id),
            ),
            keybar: RwSignal::new(
                configuration
                    .as_ref()
                    .map(TerminalLayoutConfiguration::keybar_id),
            ),
            controls: RwSignal::new(
                configuration
                    .as_ref()
                    .map(TerminalLayoutConfiguration::controls_id),
            ),
            initial_controls: RwSignal::new(
                configuration
                    .as_ref()
                    .map(TerminalLayoutConfiguration::controls_id),
            ),
            saved: RwSignal::new(configuration),
        }
    }
    pub(super) fn metadata_dirty(self) -> bool {
        self.saved.with(|saved| {
            saved.as_ref().map_or_else(
                || {
                    !self.title.get().trim().is_empty()
                        || self.menu.get().is_some()
                        || self.keybar.get().is_some()
                        || self.controls.get() != self.initial_controls.get()
                },
                |saved| {
                    self.title.get().trim() != saved.title().as_ref()
                        || self.menu.get() != Some(saved.menu_id())
                        || self.keybar.get() != Some(saved.keybar_id())
                        || self.controls.get() != Some(saved.controls_id())
                },
            )
        })
    }
    pub(super) fn appearance_dirty(self) -> bool {
        self.saved.with(|saved| {
            saved.as_ref().is_some_and(|saved| {
                self.icon.get() != *saved.icon() || self.color.get() != saved.color()
            })
        })
    }
    pub(super) fn configuration(self, tab: EditorTab) -> Option<TerminalLayoutConfiguration> {
        let saved = self.saved.get_untracked();
        match (tab, saved) {
            (EditorTab::Appearance, Some(saved)) => Some(TerminalLayoutConfiguration::new(
                saved.title().clone(),
                self.icon.get_untracked(),
                self.color.get_untracked(),
                saved.menu_id(),
                saved.keybar_id(),
                saved.controls_id(),
            )),
            (_, saved) => Some(TerminalLayoutConfiguration::new(
                TerminalLayoutTitle::try_new(self.title.get_untracked()).ok()?,
                saved
                    .as_ref()
                    .map_or_else(|| self.icon.get_untracked(), |saved| saved.icon().clone()),
                saved.as_ref().map_or_else(
                    || self.color.get_untracked(),
                    TerminalLayoutConfiguration::color,
                ),
                self.menu.get_untracked()?,
                self.keybar.get_untracked()?,
                self.controls.get_untracked()?,
            )),
        }
    }
}
#[component]
pub(super) fn LayoutMetadataFields(state: LayoutFormState, pending: Signal<bool>) -> impl IntoView {
    let i18n = use_i18n();
    let (menu_options, keybar_options) = setup_options();
    view! {
        <div class="ui-form-panel">
            <fieldset class="terminal-layout-field" disabled=move || pending.get()>
                <FieldLabel
                    for_id="terminal-layout-title"
                    label=t_string!(i18n, terminal_layouts.title_field)
                />
                <TextInput
                    id="terminal-layout-title"
                    test_id="terminal-layout-title"
                    value=state.title
                    on_input=Callback::new(move |value| state.title.set(value))
                    placeholder=t_string!(i18n, terminal_layouts.title_field)
                    aria_label=t_string!(i18n, terminal_layouts.title_field)
                    required=true
                    max_length=64
                />
            </fieldset>
            <fieldset class="terminal-layout-field" disabled=move || pending.get()>
                <FieldLabel
                    for_id="terminal-layout-menu"
                    label=t_string!(i18n, terminal_layouts.menu_field)
                />
                <Select
                    id="terminal-layout-menu"
                    test_id="terminal-layout-menu"
                    options=menu_options
                    selected_value=Signal::derive(move || {
                        state.menu.get().map(|id| id.to_string()).unwrap_or_default()
                    })
                    aria_label=t_string!(i18n, terminal_layouts.menu_field)
                    required=true
                    on_change=Callback::new(move |raw: String| {
                        if let Some(id) = raw
                            .parse::<i64>()
                            .ok()
                            .and_then(|id| CmdPaletteMenuId::try_new(id).ok())
                        {
                            state.menu.set(Some(id));
                        }
                    })
                />
            </fieldset>
            <fieldset class="terminal-layout-field" disabled=move || pending.get()>
                <FieldLabel
                    for_id="terminal-layout-keybar"
                    label=t_string!(i18n, terminal_layouts.keybar_field)
                />
                <Select
                    id="terminal-layout-keybar"
                    test_id="terminal-layout-keybar"
                    options=keybar_options
                    selected_value=Signal::derive(move || {
                        state.keybar.get().map(|id| id.to_string()).unwrap_or_default()
                    })
                    aria_label=t_string!(i18n, terminal_layouts.keybar_field)
                    required=true
                    on_change=Callback::new(move |raw: String| {
                        if let Some(id) = raw
                            .parse::<i64>()
                            .ok()
                            .and_then(|id| TerminalKeybarId::try_new(id).ok())
                        {
                            state.keybar.set(Some(id));
                        }
                    })
                />
            </fieldset>
            <LayoutControlsField state pending />
        </div>
    }
}
#[component]
pub(super) fn LayoutAppearanceFields(state: LayoutFormState) -> impl IntoView {
    let i18n = use_i18n();
    let icon = Memo::new(move |_| state.icon.get());
    let options = PROJECT_ICON_OPTIONS
        .iter()
        .map(|option| IconPickerOption::new(option.id, option.label, option.data))
        .collect::<Vec<_>>();
    view! {
        <div class="terminal-layout-appearance-heading">
            <div class="terminal-layout-appearance-description">
                <div class="terminal-layout-appearance-title">
                    <Eyebrow>{t_string!(i18n, terminal_layouts.appearance)}</Eyebrow>
                    <Show when=move || state.appearance_dirty()>
                        <Badge tone=BadgeTone::Accent>
                            {t_string!(i18n, project_detail.unsaved)}
                        </Badge>
                    </Show>
                </div>
                <p class="terminal-layout-appearance-hint">
                    {t_string!(i18n, terminal_layouts.appearance_hint)}
                </p>
            </div>
            <div class="project-appearance-summary">
                <span
                    class="terminal-layout-appearance-icon"
                    style:color=move || state.color.get().to_string()
                >
                    {move || {
                        view! {
                            <LucideIcon
                                icon=project_icon_option(icon.get().as_ref())
                                    .map_or(icondata::LuLayers, |option| option.data)
                                size=20
                            />
                        }
                    }}
                </span>
                <span class="terminal-layout-appearance-name">{move || state.title.get()}</span>
            </div>
        </div>
        <div class="terminal-layout-appearance-options">
            <IconPicker
                options
                selected_id=Signal::derive(move || state.icon.get().to_string())
                selected_color=Signal::derive(move || Some(state.color.get()))
                on_change=Callback::new(move |raw| {
                    if let Ok(icon) = TerminalLayoutIcon::try_new(raw) {
                        state.icon.set(icon);
                    }
                })
                search_test_id="terminal-layout-icon-search"
                option_test_id=Callback::new(|id| format!("terminal-layout-icon-{id}"))
            />
            <ColorPicker
                value=Signal::derive(move || Some(state.color.get()))
                on_change=Callback::new(move |color| state.color.set(color))
                input_id="terminal-layout-color".to_owned()
                input_test_id="terminal-layout-color".to_owned()
                aria_label=t_string!(i18n, terminal_layouts.color_group).to_owned()
                custom_color_label=t_string!(i18n, terminal_layouts.custom_color_input).to_owned()
            />
        </div>
    }
}

fn setup_options() -> (Signal<Vec<SelectOption>>, Signal<Vec<SelectOption>>) {
    let i18n = use_i18n();
    let menus = use_root_menus();
    let keybars = use_terminal_keybars();
    let menu_options = Signal::derive(move || {
        let mut options = vec![SelectOption::new(
            "",
            t_string!(i18n, terminal_layouts.choose),
            true,
        )];
        options.extend(
            menus
                .get()
                .and_then(Result::ok)
                .unwrap_or_default()
                .iter()
                .map(|menu| {
                    SelectOption::new(menu.menu_id().to_string(), menu.label().to_string(), false)
                }),
        );
        options
    });
    let keybar_options = Signal::derive(move || {
        let mut options = vec![SelectOption::new(
            "",
            t_string!(i18n, terminal_layouts.choose),
            true,
        )];
        options.extend(
            keybars
                .get()
                .and_then(Result::ok)
                .unwrap_or_default()
                .iter()
                .map(|keybar| {
                    SelectOption::new(keybar.id().to_string(), keybar.title().to_string(), false)
                }),
        );
        options
    });
    (menu_options, keybar_options)
}

#[component]
fn LayoutControlsField(state: LayoutFormState, pending: Signal<bool>) -> impl IntoView {
    let i18n = use_i18n();
    let controls = super::super::controls::api::use_controls();
    let control_options = Signal::derive(move || {
        controls
            .get()
            .and_then(Result::ok)
            .unwrap_or_default()
            .iter()
            .map(|controls| {
                SelectOption::new(
                    controls.id().to_string(),
                    controls.title().to_string(),
                    false,
                )
            })
            .collect::<Vec<_>>()
    });
    Effect::new(move |_| {
        if state.controls.get_untracked().is_none()
            && let Some(Ok(controls)) = controls.get()
        {
            let initial = controls.first().map(TerminalControls::id);
            state.initial_controls.set(initial);
            state.controls.set(initial);
        }
    });
    view! {
        <fieldset class="terminal-layout-field" disabled=move || pending.get()>
            <FieldLabel
                for_id="terminal-layout-controls"
                label=t_string!(i18n,floating_controls.arrangement)
            />
            <Select
                id="terminal-layout-controls"
                options=control_options
                selected_value=Signal::derive(move || {
                    state.controls.get().map(|id| id.to_string()).unwrap_or_default()
                })
                aria_label=t_string!(i18n,floating_controls.arrangement)
                required=true
                on_change=Callback::new(move |raw: String| {
                    state
                        .controls
                        .set(
                            raw
                                .parse::<i64>()
                                .ok()
                                .and_then(|id| TerminalControlsId::try_new(id).ok()),
                        );
                })
            />
        </fieldset>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_layout_is_clean_after_default_controls_load_and_after_restoring_inputs() {
        let owner = Owner::new();
        owner.with(|| {
            let state = LayoutFormState::new(None);
            let initial = Some(TerminalControlsId::try_new(1).unwrap());
            state.initial_controls.set(initial);
            state.controls.set(initial);
            assert!(!state.metadata_dirty());
            state.title.set("Mobile".to_owned());
            assert!(state.metadata_dirty());
            state.title.set(String::new());
            assert!(!state.metadata_dirty());
            state
                .controls
                .set(Some(TerminalControlsId::try_new(2).unwrap()));
            assert!(state.metadata_dirty());
            state.controls.set(initial);
            assert!(!state.metadata_dirty());
        });
    }
}
