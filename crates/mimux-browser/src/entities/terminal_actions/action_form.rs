use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    CmdPaletteActionConfiguration, CmdPaletteActionDefinition, CmdPaletteActionText,
    CmdPaletteIcon, CmdPaletteItemLabel, CmdPaletteKeypress, CmdPaletteKeypressKey,
    CmdPaletteKeypressModifier, CmdPaletteTextAction,
};
use mimux_ui_contracts::test_ids;

use super::{
    custom_action_detail,
    item_fields::{CommandPaletteItemFields, item_label_error},
};
use crate::shared::ui::{
    button::{Button, ButtonType, ButtonVariant},
    checkbox::Checkbox,
    field_label::FieldLabel,
    key_combination_picker::{
        KeyCombination, KeyCombinationModifier, KeyCombinationPicker, KeyCombinationPickerLabels,
    },
    list_item_text::ListItemText,
    text_input::{TextInput, TextInputSurface},
    toggle_group::{ToggleGroup, ToggleOption},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ActionDefinitionKind {
    Shortcut,
    Text,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ActionConfigurationError {
    InvalidItem,
    MissingCombination,
    InvalidCombination,
    InvalidText,
}

#[derive(Clone, Copy)]
struct ActionDefinitionSignals {
    kind: RwSignal<ActionDefinitionKind>,
    combination: RwSignal<Option<KeyCombination>>,
    text: RwSignal<String>,
    submit_text: RwSignal<bool>,
}

struct ActionFormInitial {
    editing: bool,
    label: String,
    icon_id: String,
    definition_kind: ActionDefinitionKind,
    combination: Option<KeyCombination>,
    text: String,
    submit_text: bool,
    preserved_definition: Option<CmdPaletteActionDefinition>,
}

impl ActionFormInitial {
    fn new(initial: Option<CmdPaletteActionConfiguration>) -> Self {
        let Some(configuration) = initial else {
            return Self {
                editing: false,
                label: String::new(),
                icon_id: "terminal".to_owned(),
                definition_kind: ActionDefinitionKind::Shortcut,
                combination: None,
                text: String::new(),
                submit_text: false,
                preserved_definition: None,
            };
        };

        let (definition_kind, combination, text, submit_text, preserved_definition) =
            match configuration.definition() {
                CmdPaletteActionDefinition::Text(action) => (
                    ActionDefinitionKind::Text,
                    None,
                    action.text().to_string(),
                    action.submit(),
                    None,
                ),
                definition @ CmdPaletteActionDefinition::Keypress(_) => {
                    let combination = editable_combination(definition);
                    let preserved_definition = combination
                        .is_none()
                        .then(|| configuration.definition().clone());
                    (
                        ActionDefinitionKind::Shortcut,
                        combination,
                        String::new(),
                        false,
                        preserved_definition,
                    )
                }
            };

        Self {
            editing: true,
            label: configuration
                .label()
                .map(ToString::to_string)
                .unwrap_or_default(),
            icon_id: configuration.icon().to_string(),
            definition_kind,
            combination,
            text,
            submit_text,
            preserved_definition,
        }
    }
}

#[component]
pub(crate) fn TerminalActionForm(
    #[prop(optional)] initial: Option<CmdPaletteActionConfiguration>,
    pending: Signal<bool>,
    on_cancel: Callback<()>,
    on_submit: Callback<CmdPaletteActionConfiguration>,
) -> impl IntoView {
    let i18n = use_i18n();
    let initial = ActionFormInitial::new(initial);
    let label = RwSignal::new(initial.label);
    let icon_id = RwSignal::new(initial.icon_id);
    let definition = ActionDefinitionSignals {
        kind: RwSignal::new(initial.definition_kind),
        combination: RwSignal::new(initial.combination),
        text: RwSignal::new(initial.text),
        submit_text: RwSignal::new(initial.submit_text),
    };
    let preserved_definition = StoredValue::new(initial.preserved_definition);
    let label_error = Signal::derive(move || {
        item_label_error(
            i18n.get_locale(),
            &label.get(),
            |locale| td_string!(locale, command_palette.action_label_invalid).to_owned(),
            |locale| td_string!(locale, command_palette.action_label_too_long).to_owned(),
        )
    });
    let submit_disabled = Signal::derive(move || {
        let preserved_definition = preserved_definition.get_value();
        pending.get()
            || build_action_configuration(
                &label.get(),
                &icon_id.get(),
                definition.kind.get(),
                definition.combination.get(),
                &definition.text.get(),
                definition.submit_text.get(),
                preserved_definition.as_ref(),
            )
            .is_err()
    });
    let submit = Callback::new(move |()| {
        let preserved_definition = preserved_definition.get_value();
        if let Ok(configuration) = build_action_configuration(
            &label.get_untracked(),
            &icon_id.get_untracked(),
            definition.kind.get_untracked(),
            definition.combination.get_untracked(),
            &definition.text.get_untracked(),
            definition.submit_text.get_untracked(),
            preserved_definition.as_ref(),
        ) {
            on_submit.run(configuration);
        }
    });

    view! {
        <form
            class="flex min-h-0 flex-1 flex-col"
            novalidate
            on:submit=move |event| {
                event.prevent_default();
                submit.run(());
            }
        >
            <ActionFormFields label icon_id definition preserved_definition label_error pending />
            <ActionFormActions editing=initial.editing pending submit_disabled on_cancel />
        </form>
    }
}

#[component]
fn ActionFormFields(
    label: RwSignal<String>,
    icon_id: RwSignal<String>,
    definition: ActionDefinitionSignals,
    preserved_definition: StoredValue<Option<CmdPaletteActionDefinition>>,
    label_error: Signal<Option<String>>,
    pending: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();

    view! {
        <div class="min-h-0 flex-1 overflow-y-auto px-3 py-3">
            <p class="rounded-xl border border-line bg-surface px-3 py-2 text-xs leading-relaxed text-dim">
                {move || t_string!(i18n, command_palette.shared_definition_notice)}
            </p>

            <CommandPaletteItemFields
                label
                icon_id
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

            {preserved_definition
                .get_value()
                .map(|definition| {
                    let detail = custom_action_detail(i18n.get_locale(), &definition);
                    view! {
                        <div class="mt-4 rounded-xl border border-line bg-surface px-3 py-3">
                            <p class="text-xs font-semibold text-text">
                                {move || t_string!(i18n, command_palette.definition_preserved)}
                            </p>
                            <p class="mt-1 text-xs leading-relaxed text-dim">{detail}</p>
                        </div>
                    }
                })}
            <Show when=move || preserved_definition.get_value().is_none()>
                <ActionDefinitionFields definition pending />
            </Show>
        </div>
    }
}

#[component]
fn ActionFormActions(
    editing: bool,
    pending: Signal<bool>,
    submit_disabled: Signal<bool>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let submit_test_id = if editing {
        test_ids::TERMINAL_ACTION_UPDATE.value()
    } else {
        test_ids::TERMINAL_ACTION_CREATE.value()
    };

    view! {
        <div class="grid shrink-0 grid-cols-2 gap-2 border-t border-line bg-surface px-3 py-3">
            <Button variant=ButtonVariant::Secondary disabled=pending on_click=on_cancel>
                {move || t_string!(i18n, common.cancel)}
            </Button>
            <Button
                button_type=ButtonType::Submit
                test_id=submit_test_id
                disabled=submit_disabled
                loading=pending
            >
                {move || {
                    if editing {
                        t_string!(i18n, command_palette.update_action)
                    } else {
                        t_string!(i18n, command_palette.create_and_place)
                    }
                }}
            </Button>
        </div>
    }
}

#[component]
fn ActionDefinitionFields(
    definition: ActionDefinitionSignals,
    pending: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let shortcut_selected =
        Signal::derive(move || definition.kind.get() == ActionDefinitionKind::Shortcut);
    let text_selected = Signal::derive(move || definition.kind.get() == ActionDefinitionKind::Text);

    view! {
        <div class="mt-4">
            <div class="flex items-center justify-between gap-3">
                <p class="text-xs font-bold uppercase tracking-overline text-faint">
                    {move || t_string!(i18n, command_palette.input_type)}
                </p>
                <ToggleGroup aria_label=t_string!(i18n, command_palette.input_type)>
                    <ToggleOption
                        selected=shortcut_selected
                        disabled=pending
                        test_id=test_ids::TERMINAL_ACTION_TYPE_SHORTCUT.value()
                        on_click=Callback::new(move |()| {
                            definition.kind.set(ActionDefinitionKind::Shortcut);
                        })
                    >
                        {move || t_string!(i18n, command_palette.shortcut)}
                    </ToggleOption>
                    <ToggleOption
                        selected=text_selected
                        disabled=pending
                        test_id=test_ids::TERMINAL_ACTION_TYPE_TEXT.value()
                        on_click=Callback::new(move |()| {
                            definition.kind.set(ActionDefinitionKind::Text);
                        })
                    >
                        {move || t_string!(i18n, command_palette.direct_text)}
                    </ToggleOption>
                </ToggleGroup>
            </div>

            {move || match definition.kind.get() {
                ActionDefinitionKind::Shortcut => {
                    view! { <ActionCombinationField combination=definition.combination /> }
                        .into_any()
                }
                ActionDefinitionKind::Text => {
                    view! { <ActionTextField definition pending /> }.into_any()
                }
            }}
        </div>
    }
}

#[component]
fn ActionTextField(definition: ActionDefinitionSignals, pending: Signal<bool>) -> impl IntoView {
    let i18n = use_i18n();
    let text_input_id = test_ids::TERMINAL_ACTION_TEXT.value().to_owned();
    let text_error =
        Signal::derive(move || action_text_error(i18n.get_locale(), &definition.text.get()));

    view! {
        <div class="mt-4 flex flex-col gap-1.5">
            <FieldLabel
                for_id=text_input_id.clone()
                label=t_string!(i18n, command_palette.terminal_text)
            />
            <TextInput
                id=text_input_id.clone()
                test_id=text_input_id
                value=definition.text
                placeholder=t_string!(i18n, command_palette.terminal_text_placeholder)
                aria_label=t_string!(i18n, command_palette.terminal_text)
                surface=TextInputSurface::Raised
                error=text_error
                disabled=pending
                required=true
            />
        </div>
        <div class="mt-3">
            <Checkbox
                attr:data-testid=test_ids::TERMINAL_ACTION_SUBMIT_TEXT.value()
                checked=definition.submit_text.into()
                disabled=pending
                aria_label=t_string!(i18n, command_palette.submit_text)
                on_change=Callback::new(move |submit| definition.submit_text.set(submit))
            >
                <ListItemText>
                    <span>{move || t_string!(i18n, command_palette.submit_text)}</span>
                    <span>{move || t_string!(i18n, command_palette.submit_text_hint)}</span>
                </ListItemText>
            </Checkbox>
        </div>
    }
}

fn action_text_error(locale: Locale, value: &str) -> Option<String> {
    if value.len() > 512 {
        return Some(td_string!(locale, command_palette.terminal_text_too_long).to_owned());
    }
    if !value.is_empty() && CmdPaletteActionText::try_new(value).is_err() {
        return Some(td_string!(locale, command_palette.terminal_text_invalid).to_owned());
    }
    None
}

#[component]
fn ActionCombinationField(combination: RwSignal<Option<KeyCombination>>) -> impl IntoView {
    let i18n = use_i18n();

    view! {
        <div class="mt-4">
            <p class="mb-2 text-xs font-bold uppercase tracking-overline text-faint">
                {move || t_string!(i18n, command_palette.key_combination)}
            </p>
            <KeyCombinationPicker
                selected=combination.into()
                on_change=Callback::new(move |selected| combination.set(Some(selected)))
                labels=action_key_combination_labels(i18n.get_locale())
                test_id=test_ids::TERMINAL_ACTION_KEY_COMBINATION.value()
            />
            <p class="mx-1 mt-2 font-mono text-xs text-accent" aria-live="polite">
                {move || selected_combination_label(i18n.get_locale(), combination.get())}
            </p>
        </div>
    }
}

fn action_key_combination_labels(locale: Locale) -> KeyCombinationPickerLabels {
    KeyCombinationPickerLabels {
        title: td_string!(locale, command_palette.choose_key_title).to_owned(),
        description: td_string!(locale, command_palette.choose_key_description).to_owned(),
        empty: td_string!(locale, command_palette.choose_key_empty).to_owned(),
        keys: td_string!(locale, command_palette.key).to_owned(),
        modifiers: td_string!(locale, command_palette.modifier).to_owned(),
        control: td_string!(locale, command_palette.control).to_owned(),
        alt: td_string!(locale, command_palette.alt).to_owned(),
        cancel: td_string!(locale, common.cancel).to_owned(),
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

fn editable_combination(definition: &CmdPaletteActionDefinition) -> Option<KeyCombination> {
    let CmdPaletteActionDefinition::Keypress(keypress) = definition else {
        return None;
    };
    let modifier = match keypress.modifier()? {
        CmdPaletteKeypressModifier::Control => KeyCombinationModifier::Control,
        CmdPaletteKeypressModifier::Alt => KeyCombinationModifier::Alt,
    };
    let mut characters = keypress.key().as_ref().chars();
    let key = characters.next()?;
    if characters.next().is_some() {
        return None;
    }
    KeyCombination::try_new(key, modifier).ok()
}

fn build_action_configuration(
    label: &str,
    icon_id: &str,
    definition_kind: ActionDefinitionKind,
    combination: Option<KeyCombination>,
    text: &str,
    submit_text: bool,
    preserved_definition: Option<&CmdPaletteActionDefinition>,
) -> Result<CmdPaletteActionConfiguration, ActionConfigurationError> {
    let label = (!label.trim().is_empty())
        .then(|| CmdPaletteItemLabel::try_new(label))
        .transpose()
        .map_err(|_| ActionConfigurationError::InvalidItem)?;
    let icon =
        CmdPaletteIcon::try_new(icon_id).map_err(|_| ActionConfigurationError::InvalidItem)?;
    let definition = match preserved_definition {
        Some(definition) => definition.clone(),
        None => match definition_kind {
            ActionDefinitionKind::Shortcut => build_keypress_definition(combination)?,
            ActionDefinitionKind::Text => build_text_definition(text, submit_text)?,
        },
    };
    Ok(CmdPaletteActionConfiguration::new(label, icon, definition))
}

fn build_text_definition(
    text: &str,
    submit: bool,
) -> Result<CmdPaletteActionDefinition, ActionConfigurationError> {
    let text =
        CmdPaletteActionText::try_new(text).map_err(|_| ActionConfigurationError::InvalidText)?;
    Ok(CmdPaletteActionDefinition::Text(CmdPaletteTextAction::new(
        text, submit,
    )))
}

fn build_keypress_definition(
    combination: Option<KeyCombination>,
) -> Result<CmdPaletteActionDefinition, ActionConfigurationError> {
    let combination = combination.ok_or(ActionConfigurationError::MissingCombination)?;
    let key = CmdPaletteKeypressKey::try_new(combination.key().to_string())
        .map_err(|_| ActionConfigurationError::InvalidCombination)?;
    let modifier = match combination.modifier() {
        KeyCombinationModifier::Control => CmdPaletteKeypressModifier::Control,
        KeyCombinationModifier::Alt => CmdPaletteKeypressModifier::Alt,
    };
    let keypress = CmdPaletteKeypress::try_new(key, Some(modifier))
        .map_err(|_| ActionConfigurationError::InvalidCombination)?;
    Ok(CmdPaletteActionDefinition::Keypress(keypress))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_configuration_requires_and_preserves_the_strict_shortcut() {
        let combination = KeyCombination::try_new('L', KeyCombinationModifier::Control).unwrap();
        let configuration = build_action_configuration(
            "Clear",
            "eraser",
            ActionDefinitionKind::Shortcut,
            Some(combination),
            "",
            false,
            None,
        )
        .unwrap();

        let keypress = match configuration.definition() {
            CmdPaletteActionDefinition::Keypress(keypress) => Some(keypress),
            CmdPaletteActionDefinition::Text(_) => None,
        }
        .unwrap();
        assert_eq!(keypress.key().as_ref(), "l");
        assert_eq!(
            keypress.modifier(),
            Some(CmdPaletteKeypressModifier::Control)
        );
        assert_eq!(
            build_action_configuration(
                "Clear",
                "eraser",
                ActionDefinitionKind::Shortcut,
                None,
                "",
                false,
                None,
            ),
            Err(ActionConfigurationError::MissingCombination)
        );
    }

    #[test]
    fn action_configuration_builds_direct_text_with_optional_submit() {
        for submit in [false, true] {
            let configuration = build_action_configuration(
                "Git status",
                "terminal",
                ActionDefinitionKind::Text,
                None,
                "git status --short",
                submit,
                None,
            )
            .unwrap();
            let expected = CmdPaletteActionDefinition::Text(CmdPaletteTextAction::new(
                CmdPaletteActionText::try_new("git status --short").unwrap(),
                submit,
            ));

            assert_eq!(configuration.definition(), &expected);
        }

        assert_eq!(
            build_action_configuration(
                "Empty",
                "terminal",
                ActionDefinitionKind::Text,
                None,
                "",
                false,
                None,
            ),
            Err(ActionConfigurationError::InvalidText)
        );
    }

    #[test]
    fn action_configuration_accepts_an_icon_without_a_label() {
        let configuration = build_action_configuration(
            "",
            "terminal",
            ActionDefinitionKind::Text,
            None,
            "hx",
            true,
            None,
        )
        .unwrap();

        assert_eq!(configuration.label(), None);
        assert_eq!(configuration.icon().as_ref(), "terminal");
    }

    #[test]
    fn existing_strict_shortcuts_are_editable() {
        let definition = build_keypress_definition(Some(
            KeyCombination::try_new('G', KeyCombinationModifier::Control).unwrap(),
        ))
        .unwrap();

        assert_eq!(
            editable_combination(&definition),
            Some(KeyCombination::try_new('G', KeyCombinationModifier::Control).unwrap())
        );
    }

    #[test]
    fn unsupported_definitions_are_preserved_while_editing_metadata() {
        let definition = CmdPaletteActionDefinition::Keypress(
            CmdPaletteKeypress::try_new(CmdPaletteKeypressKey::try_new("|").unwrap(), None)
                .unwrap(),
        );

        let configuration = build_action_configuration(
            "Pipe input",
            "split",
            ActionDefinitionKind::Shortcut,
            None,
            "",
            false,
            Some(&definition),
        )
        .unwrap();

        assert_eq!(configuration.definition(), &definition);
        assert_eq!(editable_combination(&definition), None);
    }

    #[test]
    fn existing_text_actions_are_editable_with_their_submit_choice() {
        let configuration = CmdPaletteActionConfiguration::new(
            Some(mimux_models::CmdPaletteItemLabel::try_new("Git status").unwrap()),
            mimux_models::CmdPaletteIcon::try_new("terminal").unwrap(),
            CmdPaletteActionDefinition::Text(CmdPaletteTextAction::new(
                CmdPaletteActionText::try_new("git status").unwrap(),
                true,
            )),
        );

        let initial = ActionFormInitial::new(Some(configuration));

        assert_eq!(initial.definition_kind, ActionDefinitionKind::Text);
        assert_eq!(initial.text, "git status");
        assert!(initial.submit_text);
        assert!(initial.preserved_definition.is_none());
    }
}
