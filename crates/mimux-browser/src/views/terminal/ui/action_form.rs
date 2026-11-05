mod model;

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{TerminalActionConfiguration, TerminalActionDefinition};
use mimux_ui_contracts::test_ids;

use self::model::{
    ActionConfigurationError, ActionDefinitionKind, ActionFormErrors, ActionFormField,
    ActionFormSetup, ActionFormValues,
};
use super::item_fields::CommandPaletteItemFields;
use crate::{
    shared::ui::{
        button::{Button, ButtonType, ButtonVariant},
        checkbox::Checkbox,
        color_picker::ColorPicker,
        field_label::FieldLabel,
        guided_tour::GuidedTourAnchor,
        icon_button::{IconButton, IconButtonVariant},
        key_combination_picker::{
            KeyCombination, KeyCombinationPicker, KeyCombinationPickerLabels,
        },
        list_item_text::ListItemText,
        lucide_icon::LucideIcon,
        selectable_tile::{SelectableTile, SelectableTilePresentation},
        text_input::{TextInput, TextInputSurface},
        toggle_group::{ToggleGroup, ToggleOption},
    },
    views::terminal::terminal_actions::terminal_action_detail,
};

const ACTION_FORM_ID: &str = "terminal-action-form";
const TEXT_INPUT_NAME: &str = "text";

pub(crate) const LABEL_TOUR_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("action-form-label");
pub(crate) const INPUT_TOUR_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("action-form-input");
pub(crate) const COLOR_TOUR_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("action-form-color");
pub(crate) const SAVE_TOUR_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("action-form-save");

#[component]
pub(crate) fn TerminalActionForm(
    #[prop(optional)] dirty: Option<RwSignal<bool>>,
    #[prop(optional_no_strip)] initial: Option<TerminalActionConfiguration>,
    pending: Signal<bool>,
    submit_disabled: RwSignal<bool>,
    on_submit: Callback<TerminalActionConfiguration>,
    #[prop(optional, into)] saved: Signal<Option<TerminalActionConfiguration>>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let i18n = use_i18n();
    let reset_definition = initial
        .as_ref()
        .map(|configuration| configuration.definition().clone());
    let ActionFormSetup {
        values: initial_values,
        preserved_definition,
    } = ActionFormSetup::new(initial, i18n.get_locale());
    let baseline = StoredValue::new(initial_values.clone());
    let preserved_definition = StoredValue::new(preserved_definition);
    let values = RwSignal::new(initial_values);
    let errors = Memo::new(move |_| values.with(ActionFormValues::validation_errors));
    let unsaved = Memo::new(move |_| {
        saved.get().map_or_else(
            || values.get() != baseline.get_value(),
            |configuration| {
                values.with(|values| {
                    values
                        .configuration(preserved_definition.get_value().as_ref())
                        .ok()
                        != Some(configuration)
                })
            },
        )
    });
    crate::shared::unsaved_changes::use_unsaved_changes(move || unsaved.get());
    if let Some(dirty) = dirty {
        Effect::new(move |_| dirty.set(unsaved.get()));
        on_cleanup(move || {
            dirty.try_set(false);
        });
    }
    let form_valid = Memo::new(move |_| errors.with(ActionFormErrors::is_empty));
    let locale = Signal::derive(move || i18n.get_locale());
    let label_error = localized_action_field_error(errors, ActionFormField::Label, locale);
    Effect::new(move |_| submit_disabled.set(pending.get() || !form_valid.get() || !unsaved.get()));
    on_cleanup(move || {
        submit_disabled.try_set(true);
    });
    let submit = Callback::new(move |()| {
        if submit_disabled.get_untracked() {
            return;
        }
        let preserved_definition = preserved_definition.get_value();
        let Ok(configuration) =
            values.with_untracked(|values| values.configuration(preserved_definition.as_ref()))
        else {
            return;
        };
        on_submit.run(configuration);
    });

    view! {
        <form
            id=ACTION_FORM_ID
            class="ui-form-screen"
            novalidate
            on:submit=move |event| {
                event.prevent_default();
                submit.run(());
            }
        >
            <div class="ui-form-body">
                <fieldset class="ui-form-panel" disabled=move || pending.get()>
                    <ActionFormFields values errors preserved_definition label_error pending />
                </fieldset>
                {children.map(|children| children())}
                {reset_definition
                    .map(|definition| {
                        view! {
                            <Button
                                test_id=test_ids::TERMINAL_ACTION_RESET_APPEARANCE.value()
                                variant=ButtonVariant::Ghost
                                disabled=pending
                                on_click=Callback::new(move |()| {
                                    on_submit
                                        .run(
                                            TerminalActionConfiguration::with_default_appearance(
                                                definition.clone(),
                                            ),
                                        );
                                })
                            >
                                {move || t_string!(i18n, terminal_actions.reset_appearance)}
                            </Button>
                        }
                    })}
            </div>
        </form>
    }
}

#[component]
fn ActionFormFields(
    values: RwSignal<ActionFormValues>,
    errors: Memo<ActionFormErrors>,
    preserved_definition: StoredValue<Option<TerminalActionDefinition>>,
    label_error: Signal<Option<String>>,
    pending: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let label = Signal::derive(move || values.with(|values| values.label_input().to_owned()));
    let icon_id = Signal::derive(move || values.with(|values| values.icon_id_input().to_owned()));
    let color =
        Signal::derive(move || values.with(|values| values.validated_color().ok().flatten()));

    view! {
        <div class="terminal-action-form-description">
            <p class="terminal-action-form-hint">
                {move || t_string!(i18n, command_palette.shared_definition_notice)}
            </p>

            <div data-tour=LABEL_TOUR_ANCHOR.value()>
                <CommandPaletteItemFields
                    label
                    icon_id
                    color
                    on_label_input=Callback::new(move |value: String| {
                        values.update(|values| values.set_label(value));
                    })
                    on_icon_change=Callback::new(move |value: String| {
                        values.update(|values| values.set_icon_id(value));
                    })
                    label_text=t_string!(i18n, command_palette.action_label).to_owned()
                    label_placeholder=t_string!(i18n, command_palette.action_label_placeholder)
                        .to_owned()
                    label_input_id=test_ids::TERMINAL_ACTION_LABEL.value().to_owned()
                    icon_search_test_id=test_ids::TERMINAL_ACTION_ICON_SEARCH.value().to_owned()
                    icon_option_test_id=Callback::new(|icon_id: String| {
                        test_ids::terminal_action_icon_option(&icon_id)
                    })
                    error=label_error
                    disabled=pending
                    label_required=false
                />
            </div>

            {preserved_definition
                .get_value()
                .map(|definition| {
                    let detail = terminal_action_detail(i18n.get_locale(), &definition);
                    view! {
                        <div class="terminal-action-built-in-help">
                            <p class="terminal-action-built-in-title">
                                {move || t_string!(i18n, command_palette.definition_preserved)}
                            </p>
                            <p class="terminal-action-built-in-detail">{detail}</p>
                        </div>
                    }
                })}
            <Show when=move || preserved_definition.get_value().is_none()>
                <ActionDefinitionFields values errors pending />
            </Show>
            <ActionColorField values pending />
        </div>
    }
}

#[component]
pub(crate) fn TerminalActionFormSubmit(
    editing: bool,
    pending: Signal<bool>,
    disabled: RwSignal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let submit_test_id = if editing {
        test_ids::TERMINAL_ACTION_UPDATE.value()
    } else {
        test_ids::TERMINAL_ACTION_CREATE.value()
    };
    let label = if editing {
        t_string!(i18n, command_palette.update_action)
    } else {
        t_string!(i18n, command_palette.create_and_place)
    };
    view! {
        <IconButton
            variant=IconButtonVariant::Primary
            attr:data-tour=SAVE_TOUR_ANCHOR.value()
            button_type=ButtonType::Submit
            form_id=ACTION_FORM_ID
            test_id=submit_test_id
            aria_label=label
            disabled
            aria_busy=pending
        >
            <LucideIcon icon=icondata::LuSave size=18 />
        </IconButton>
    }
}

#[component]
fn ActionColorField(values: RwSignal<ActionFormValues>, pending: Signal<bool>) -> impl IntoView {
    let i18n = use_i18n();
    let color =
        Signal::derive(move || values.with(|values| values.validated_color().ok().flatten()));
    view! {
        <details class="ui-appearance-disclosure" data-tour=COLOR_TOUR_ANCHOR.value()>
            <summary>
                <span
                    class="terminal-action-appearance-icon"
                    style:color=move || color.get().map(|color| color.to_string())
                >
                    <LucideIcon icon=icondata::LuPalette size=20 />
                </span>
                <span>{t_string!(i18n, command_palette.color_label)}</span>
                <small>
                    {move || {
                        color
                            .get()
                            .map_or_else(
                                || t_string!(i18n, command_palette.theme_color).to_owned(),
                                |color| color.to_string(),
                            )
                    }}
                </small>
                <LucideIcon icon=icondata::LuChevronDown size=16 />
            </summary>
            <fieldset disabled=move || pending.get() class="terminal-action-appearance-fields">
                <ColorPicker
                    value=color
                    on_change=Callback::new(move |color: mimux_models::rgb_color::RgbColor| {
                        values.update(|values| values.set_color_override(color.to_string()));
                    })
                    input_id=test_ids::TERMINAL_ACTION_COLOR.value().to_owned()
                    input_test_id=test_ids::TERMINAL_ACTION_COLOR.value().to_owned()
                    aria_label=t_string!(i18n, command_palette.color_group).to_owned()
                    custom_color_label=t_string!(i18n, command_palette.custom_color_input)
                        .to_owned()
                />
                <div class="terminal-action-color-picker">
                    <SelectableTile
                        presentation=SelectableTilePresentation::Text
                        aria_label=t_string!(i18n, command_palette.theme_color)
                        selected=Signal::derive(move || color.get().is_none())
                        on_click=Callback::new(move |()| {
                            values.update(|values| values.set_color_override(String::new()));
                        })
                    >
                        {move || t_string!(i18n, command_palette.theme_color)}
                    </SelectableTile>
                </div>
            </fieldset>
        </details>
    }
}

#[component]
fn ActionDefinitionFields(
    values: RwSignal<ActionFormValues>,
    errors: Memo<ActionFormErrors>,
    pending: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let shortcut_selected = Signal::derive(move || {
        values.with(|values| values.definition_kind() == ActionDefinitionKind::Shortcut)
    });
    let text_selected = Signal::derive(move || {
        values.with(|values| values.definition_kind() == ActionDefinitionKind::Text)
    });

    view! {
        <div class="terminal-action-form-section" data-tour=INPUT_TOUR_ANCHOR.value()>
            <div class="terminal-action-input-heading">
                <p class="ui-field-label">{move || t_string!(i18n, command_palette.input_type)}</p>
                <ToggleGroup aria_label=t_string!(i18n, command_palette.input_type)>
                    <ToggleOption
                        selected=shortcut_selected
                        disabled=pending
                        test_id=test_ids::TERMINAL_ACTION_TYPE_SHORTCUT.value()
                        on_click=Callback::new(move |()| {
                            values
                                .update(|values| {
                                    values.set_definition_kind(ActionDefinitionKind::Shortcut);
                                });
                        })
                    >
                        {move || t_string!(i18n, command_palette.shortcut)}
                    </ToggleOption>
                    <ToggleOption
                        selected=text_selected
                        disabled=pending
                        test_id=test_ids::TERMINAL_ACTION_TYPE_TEXT.value()
                        on_click=Callback::new(move |()| {
                            values
                                .update(|values| {
                                    values.set_definition_kind(ActionDefinitionKind::Text);
                                });
                        })
                    >
                        {move || t_string!(i18n, command_palette.direct_text)}
                    </ToggleOption>
                </ToggleGroup>
            </div>

            {move || {
                match values.with(ActionFormValues::definition_kind) {
                    ActionDefinitionKind::Shortcut => {
                        view! { <ActionCombinationField values /> }.into_any()
                    }
                    ActionDefinitionKind::Text => {
                        view! { <ActionTextField values errors pending /> }.into_any()
                    }
                }
            }}
        </div>
    }
}

#[component]
fn ActionTextField(
    values: RwSignal<ActionFormValues>,
    errors: Memo<ActionFormErrors>,
    pending: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let text_input_id = test_ids::TERMINAL_ACTION_TEXT.value().to_owned();
    let locale = Signal::derive(move || i18n.get_locale());
    let text_error = localized_action_field_error(errors, ActionFormField::Text, locale);
    let text = Signal::derive(move || values.with(|values| values.text_input().to_owned()));
    let submit_text = Signal::derive(move || values.with(ActionFormValues::submit_text));

    view! {
        <div class="terminal-action-value-field">
            <FieldLabel
                for_id=text_input_id.clone()
                label=t_string!(i18n, command_palette.terminal_text)
            />
            <TextInput
                id=text_input_id.clone()
                name=TEXT_INPUT_NAME
                test_id=text_input_id
                value=text
                on_input=Callback::new(move |value: String| {
                    values.update(|values| values.set_text(value));
                })
                placeholder=t_string!(i18n, command_palette.terminal_text_placeholder)
                aria_label=t_string!(i18n, command_palette.terminal_text)
                surface=TextInputSurface::Raised
                error=text_error
                disabled=pending
                required=true
            />
        </div>
        <div class="terminal-action-input-options">
            <Checkbox
                attr:data-testid=test_ids::TERMINAL_ACTION_SUBMIT_TEXT.value()
                checked=submit_text
                disabled=pending
                aria_label=t_string!(i18n, command_palette.submit_text)
                on_change=Callback::new(move |submit: bool| {
                    values.update(|values| values.set_submit_text(submit));
                })
            >
                <ListItemText>
                    <span>{move || t_string!(i18n, command_palette.submit_text)}</span>
                    <span>{move || t_string!(i18n, command_palette.submit_text_hint)}</span>
                </ListItemText>
            </Checkbox>
        </div>
    }
}

#[component]
fn ActionCombinationField(values: RwSignal<ActionFormValues>) -> impl IntoView {
    let i18n = use_i18n();
    let combination = Signal::derive(move || values.with(ActionFormValues::combination));

    view! {
        <div class="terminal-action-form-section">
            <p class="ui-field-label terminal-action-preview-label">
                {move || t_string!(i18n, command_palette.key_combination)}
            </p>
            <KeyCombinationPicker
                selected=combination
                on_change=Callback::new(move |selected| {
                    values.update(|values| values.set_combination(selected));
                })
                labels=action_key_combination_labels(i18n.get_locale())
                test_id=test_ids::TERMINAL_ACTION_KEY_COMBINATION.value()
            />
            <p class="terminal-action-preview-output" aria-live="polite">
                {move || selected_combination_label(i18n.get_locale(), combination.get())}
            </p>
        </div>
    }
}

fn localized_action_field_error(
    errors: Memo<ActionFormErrors>,
    field: ActionFormField,
    locale: Signal<Locale>,
) -> Signal<Option<String>> {
    Signal::derive(move || {
        errors.with(|errors| {
            errors
                .for_field(field)
                .find_map(|error| action_validation_error_message(locale.get(), *error))
        })
    })
}

fn action_validation_error_message(
    locale: Locale,
    error: ActionConfigurationError,
) -> Option<String> {
    let message = match error {
        ActionConfigurationError::InvalidLabel => {
            td_string!(locale, command_palette.action_label_invalid)
        }
        ActionConfigurationError::LabelTooLong => {
            td_string!(locale, command_palette.action_label_too_long)
        }
        ActionConfigurationError::InvalidText => {
            td_string!(locale, command_palette.terminal_text_invalid)
        }
        ActionConfigurationError::TextTooLong => {
            td_string!(locale, command_palette.terminal_text_too_long)
        }
        ActionConfigurationError::InvalidIcon
        | ActionConfigurationError::InvalidColor
        | ActionConfigurationError::MissingCombination
        | ActionConfigurationError::MissingText
        | ActionConfigurationError::MissingPreservedDefinition => return None,
    };
    Some(message.to_owned())
}

fn action_key_combination_labels(locale: Locale) -> KeyCombinationPickerLabels {
    KeyCombinationPickerLabels {
        title: td_string!(locale, command_palette.choose_key_title).to_owned(),
        description: td_string!(locale, command_palette.choose_key_description).to_owned(),
        empty: td_string!(locale, command_palette.choose_key_empty).to_owned(),
        keys: td_string!(locale, command_palette.character_keys).to_owned(),
        special_keys: td_string!(locale, command_palette.special_keys).to_owned(),
        function_keys: td_string!(locale, command_palette.function_keys).to_owned(),
        modifiers: td_string!(locale, command_palette.modifier).to_owned(),
        control: td_string!(locale, command_palette.control).to_owned(),
        alt: td_string!(locale, command_palette.alt).to_owned(),
        close: td_string!(locale, common.close).to_owned(),
        apply: td_string!(locale, command_palette.apply).to_owned(),
    }
}

fn selected_combination_label(locale: Locale, combination: Option<KeyCombination>) -> String {
    combination.map_or_else(
        || td_string!(locale, command_palette.no_key_combination).to_owned(),
        |combination| {
            let control = td_string!(locale, command_palette.control);
            let alt = td_string!(locale, command_palette.alt);
            td_string!(
                locale,
                command_palette.sends_combination,
                combination = combination.label(control, alt)
            )
        },
    )
}
