use std::collections::HashMap;

use leptos::prelude::*;
use leptos_forms_rs::{
    FieldMetadata, Form, FormHandle, ValidationErrors,
    core::types::{FieldType, FieldValue},
    use_field_error, use_form,
};
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    CmdPaletteMenuTarget, TerminalAction, TerminalActionIcon, TerminalActionId, TerminalActionLabel,
};
use mimux_ui_contracts::test_ids;
use serde::{Deserialize, Serialize};

use super::CommandPaletteEditorState;
use crate::{
    shared::{
        grpc::RequestError,
        ui::{
            button::ButtonType,
            dialog::{
                DialogRoot, DialogSheet, DialogSheetPresentation, DialogTrigger,
                DialogTriggerPresentation, use_dialog_control,
            },
            icon_button::{IconButton, IconButtonVariant},
            lucide_icon::LucideIcon,
        },
        unsaved_changes::use_unsaved_changes,
    },
    views::terminal::{
        terminal_actions::item_configuration::{
            CommandPaletteItemConfiguration, CommandPaletteItemConfigurationError,
        },
        ui::{action_chooser::TerminalActionChoices, item_fields::CommandPaletteItemFields},
    },
};

const LABEL_FIELD: &str = "label";
const ICON_FIELD: &str = "icon_id";
const FIRST_ENTRY_FIELD: &str = "first_entry";
const FIRST_ENTRY_TARGET_PROPERTY: &str = "target";
const FIRST_ENTRY_LABEL_PROPERTY: &str = "label";
const INVALID_LABEL: &str = "invalid_label";
const LABEL_TOO_LONG: &str = "label_too_long";
const INVALID_ICON: &str = "invalid_icon";
const MISSING_FIRST_ENTRY: &str = "missing_first_entry";

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct CommandPaletteMenuFormValues {
    label: String,
    icon_id: String,
    first_entry: Option<CommandPaletteMenuFormFirstEntry>,
}

impl CommandPaletteMenuFormValues {
    fn label_input(&self) -> &str {
        &self.label
    }

    fn icon_id_input(&self) -> &str {
        &self.icon_id
    }

    fn first_entry(&self) -> Option<(TerminalActionId, String)> {
        self.first_entry
            .as_ref()
            .and_then(CommandPaletteMenuFormFirstEntry::selection)
    }

    fn validated(&self) -> Result<NewCommandPaletteMenu, ValidationErrors> {
        let mut errors = ValidationErrors::new();
        let item = match CommandPaletteItemConfiguration::try_new(
            self.label.clone(),
            self.icon_id.clone(),
        ) {
            Ok(item) => Some(item),
            Err(CommandPaletteItemConfigurationError::InvalidLabel) => {
                errors.add_field_error(LABEL_FIELD, INVALID_LABEL.to_owned());
                None
            }
            Err(CommandPaletteItemConfigurationError::LabelTooLong) => {
                errors.add_field_error(LABEL_FIELD, LABEL_TOO_LONG.to_owned());
                None
            }
            Err(CommandPaletteItemConfigurationError::InvalidIcon) => {
                errors.add_field_error(ICON_FIELD, INVALID_ICON.to_owned());
                None
            }
        };
        let first_target = self
            .first_entry()
            .map(|(target, _)| CmdPaletteMenuTarget::Action(target));
        if first_target.is_none() {
            errors.add_field_error(FIRST_ENTRY_FIELD, MISSING_FIRST_ENTRY.to_owned());
        }

        match (item, first_target) {
            (Some(item), Some(first_target)) => {
                let (label, icon) = item.into_parts();
                Ok(NewCommandPaletteMenu {
                    label,
                    icon,
                    first_target,
                })
            }
            _ => Err(errors),
        }
    }
}

impl Form for CommandPaletteMenuFormValues {
    fn field_metadata() -> Vec<FieldMetadata> {
        [
            (LABEL_FIELD, FieldType::Text, true),
            (ICON_FIELD, FieldType::Text, true),
            (
                FIRST_ENTRY_FIELD,
                FieldType::Nested("CommandPaletteMenuFormFirstEntry".to_owned()),
                true,
            ),
        ]
        .into_iter()
        .map(|(name, field_type, is_required)| FieldMetadata {
            name: name.to_owned(),
            field_type,
            is_required,
            ..FieldMetadata::default()
        })
        .collect()
    }

    fn validate(&self) -> Result<(), ValidationErrors> {
        self.validated().map(|_| ())
    }

    fn default_values() -> Self {
        Self {
            label: String::new(),
            icon_id: "folder-tree".to_owned(),
            first_entry: None,
        }
    }

    fn get_field_value(&self, field_name: &str) -> FieldValue {
        match field_name {
            LABEL_FIELD => self.label.clone().into(),
            ICON_FIELD => self.icon_id.clone().into(),
            FIRST_ENTRY_FIELD => self.first_entry.as_ref().map_or(
                FieldValue::Null,
                CommandPaletteMenuFormFirstEntry::field_value,
            ),
            _ => FieldValue::Null,
        }
    }

    fn set_field_value(&mut self, field_name: &str, value: FieldValue) {
        match (field_name, value) {
            (LABEL_FIELD, FieldValue::String(value)) => self.label = value,
            (ICON_FIELD, FieldValue::String(value)) => self.icon_id = value,
            (FIRST_ENTRY_FIELD, value) => {
                self.first_entry = CommandPaletteMenuFormFirstEntry::from_field_value(value);
            }
            _ => {}
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct CommandPaletteMenuFormFirstEntry {
    target: String,
    label: String,
}

impl CommandPaletteMenuFormFirstEntry {
    fn new((target, label): (TerminalActionId, String)) -> Self {
        Self {
            target: target.to_string(),
            label,
        }
    }

    fn selection(&self) -> Option<(TerminalActionId, String)> {
        let target = TerminalActionId::try_new(self.target.parse::<i64>().ok()?).ok()?;
        Some((target, self.label.clone()))
    }

    fn field_value(&self) -> FieldValue {
        FieldValue::Object(HashMap::from([
            (
                FIRST_ENTRY_TARGET_PROPERTY.to_owned(),
                self.target.clone().into(),
            ),
            (
                FIRST_ENTRY_LABEL_PROPERTY.to_owned(),
                self.label.clone().into(),
            ),
        ]))
    }

    fn from_field_value(value: FieldValue) -> Option<Self> {
        let FieldValue::Object(mut properties) = value else {
            return None;
        };
        let FieldValue::String(target) = properties.remove(FIRST_ENTRY_TARGET_PROPERTY)? else {
            return None;
        };
        let FieldValue::String(label) = properties.remove(FIRST_ENTRY_LABEL_PROPERTY)? else {
            return None;
        };
        Some(Self { target, label })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct NewCommandPaletteMenu {
    label: TerminalActionLabel,
    icon: TerminalActionIcon,
    first_target: CmdPaletteMenuTarget,
}

impl NewCommandPaletteMenu {
    pub(super) fn into_parts(
        self,
    ) -> (
        TerminalActionLabel,
        TerminalActionIcon,
        CmdPaletteMenuTarget,
    ) {
        (self.label, self.icon, self.first_target)
    }
}

#[component]
pub(super) fn CommandPaletteMenuForm(
    state: CommandPaletteEditorState,
    dirty: RwSignal<bool>,
    actions: Signal<Vec<TerminalAction>>,
    actions_resource: LocalResource<Result<Vec<TerminalAction>, RequestError>>,
    submit_disabled: RwSignal<bool>,
    on_submit: Callback<NewCommandPaletteMenu>,
) -> impl IntoView {
    let i18n = use_i18n();
    let (form, _, _) = use_form(CommandPaletteMenuFormValues::default_values());
    let values = form.values();
    let form_dirty =
        Memo::new(move |_| values.get() != CommandPaletteMenuFormValues::default_values());
    use_unsaved_changes(move || form_dirty.get());
    Effect::new(move |_| dirty.set(form_dirty.get()));
    on_cleanup(move || {
        dirty.try_set(false);
        submit_disabled.try_set(true);
    });
    let _ = form.validate();
    let label = Signal::derive(move || values.with(|values| values.label_input().to_owned()));
    let icon_id = Signal::derive(move || values.with(|values| values.icon_id_input().to_owned()));
    let first_entry =
        Signal::derive(move || values.with(CommandPaletteMenuFormValues::first_entry));
    let locale = Signal::derive(move || i18n.get_locale());
    let label_error =
        submenu_label_error(state, use_field_error(&form, LABEL_FIELD), locale, label);
    let form_valid = form.is_valid();
    Effect::new(move |_| {
        submit_disabled.set(!form_valid.get() || submenu_label_exists(state, &label.get()));
    });
    let label_form = form.clone();
    let icon_form = form.clone();
    let first_entry_form = form.clone();
    let submit_form = form.clone();
    let submit = Callback::new(move |()| {
        if submit_disabled.get_untracked() {
            return;
        }
        let Ok(values) = submit_form.submit() else {
            return;
        };
        let Ok(menu) = values.validated() else {
            submit_form.mark_not_submitting();
            return;
        };
        submit_form.mark_not_submitting();
        on_submit.run(menu);
    });

    view! {
        <form
            id="command-palette-submenu-form"
            class="ui-form-screen"
            novalidate
            on:submit=move |event| {
                event.prevent_default();
                submit.run(());
            }
        >
            <div class="ui-form-body">
                <div class="ui-form-panel">
                    <p class="terminal-menu-form-description">
                        {move || t_string!(i18n, command_palette.submenu_notice)}
                    </p>

                    <CommandPaletteItemFields
                        label
                        icon_id
                        on_label_input=Callback::new(move |value| {
                            set_menu_form_field(&label_form, LABEL_FIELD, value);
                        })
                        on_icon_change=Callback::new(move |value| {
                            set_menu_form_field(&icon_form, ICON_FIELD, value);
                        })
                        label_text=t_string!(i18n, command_palette.menu_label).to_owned()
                        label_placeholder=t_string!(i18n, command_palette.menu_label_placeholder)
                            .to_owned()
                        label_input_id=test_ids::COMMAND_PALETTE_SUBMENU_LABEL.value().to_owned()
                        icon_search_test_id=test_ids::COMMAND_PALETTE_SUBMENU_ICON_SEARCH
                            .value()
                            .to_owned()
                        icon_option_test_id=Callback::new(|icon_id: String| {
                            test_ids::command_palette_submenu_icon_option(&icon_id)
                        })
                        error=label_error
                    />

                    <div class="terminal-menu-form-parent">
                        <p class="ui-field-label terminal-menu-form-parent-label">
                            {move || t_string!(i18n, command_palette.first_entry)}
                        </p>
                        <FirstEntryPicker
                            actions
                            actions_resource
                            first_entry
                            on_select=Callback::new(move |selection| {
                                set_menu_form_first_entry(&first_entry_form, selection);
                            })
                        />
                        <p class="terminal-menu-form-parent-hint">
                            {move || t_string!(i18n, command_palette.first_entry_hint)}
                        </p>
                    </div>
                </div>

            </div>
        </form>
    }
}

#[component]
pub(super) fn CommandPaletteMenuSubmit(disabled: RwSignal<bool>) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <IconButton
            variant=IconButtonVariant::Primary
            button_type=ButtonType::Submit
            form_id="command-palette-submenu-form"
            disabled
            test_id=test_ids::COMMAND_PALETTE_SUBMENU_SUBMIT.value()
            aria_label=t_string!(i18n, command_palette.create_submenu)
        >
            <LucideIcon icon=icondata::LuSave size=18 />
        </IconButton>
    }
}

fn submenu_label_error(
    state: CommandPaletteEditorState,
    field_errors: Memo<Vec<String>>,
    locale: Signal<Locale>,
    label: Signal<String>,
) -> Signal<Option<String>> {
    Signal::derive(move || {
        let value = label.get();
        let validation_error = field_errors.with(|errors| {
            errors.iter().find_map(|error| {
                submenu_label_validation_error_message(locale.get(), &value, error)
            })
        });
        if validation_error.is_some() {
            return validation_error;
        }
        submenu_label_exists(state, &value)
            .then(|| td_string!(locale.get(), command_palette.menu_label_duplicate).to_owned())
    })
}

fn submenu_label_validation_error_message(
    locale: Locale,
    value: &str,
    error: &str,
) -> Option<String> {
    let message = match error {
        INVALID_LABEL if !value.trim().is_empty() => {
            td_string!(locale, command_palette.menu_label_invalid)
        }
        LABEL_TOO_LONG => td_string!(locale, command_palette.menu_label_too_long),
        _ => return None,
    };
    Some(message.to_owned())
}

fn set_menu_form_field(
    form: &FormHandle<CommandPaletteMenuFormValues>,
    field_name: &str,
    value: String,
) {
    form.set_field_value(field_name, value.into());
    let _ = form.validate();
}

fn set_menu_form_first_entry(
    form: &FormHandle<CommandPaletteMenuFormValues>,
    selection: (TerminalActionId, String),
) {
    let entry = CommandPaletteMenuFormFirstEntry::new(selection);
    form.set_field_value(FIRST_ENTRY_FIELD, entry.field_value());
    let _ = form.validate();
}

fn submenu_label_exists(state: CommandPaletteEditorState, value: &str) -> bool {
    let Ok(label) = TerminalActionLabel::try_new(value.to_owned()) else {
        return false;
    };
    state.draft.with(|draft| {
        draft
            .as_ref()
            .is_some_and(|draft| draft.contains_menu_label(&label))
    })
}

#[component]
fn FirstEntryPicker(
    actions: Signal<Vec<TerminalAction>>,
    actions_resource: LocalResource<Result<Vec<TerminalAction>, RequestError>>,
    first_entry: Signal<Option<(TerminalActionId, String)>>,
    on_select: Callback<(TerminalActionId, String)>,
) -> impl IntoView {
    let i18n = use_i18n();

    view! {
        <DialogRoot>
            <DialogTrigger
                presentation=DialogTriggerPresentation::FullWidthDashed
                test_id=test_ids::COMMAND_PALETTE_SUBMENU_FIRST_ENTRY.value()
            >
                <span class="terminal-menu-form-delete-label">
                    <LucideIcon icon=icondata::LuListStart size=18 />
                    {move || {
                        first_entry
                            .get()
                            .map_or_else(
                                || {
                                    t_string!(i18n, command_palette.choose_first_entry).to_owned()
                                },
                                |(_, label)| label,
                            )
                    }}
                </span>
            </DialogTrigger>
            <FirstEntryPickerSheet actions actions_resource first_entry on_select />
        </DialogRoot>
    }
}

#[component]
fn FirstEntryPickerSheet(
    actions: Signal<Vec<TerminalAction>>,
    actions_resource: LocalResource<Result<Vec<TerminalAction>, RequestError>>,
    first_entry: Signal<Option<(TerminalActionId, String)>>,
    on_select: Callback<(TerminalActionId, String)>,
) -> impl IntoView {
    let i18n = use_i18n();
    let dialog = use_dialog_control();
    let selected_target = Signal::derive(move || first_entry.get().map(|(target, _)| target));
    let select = Callback::new(move |selection| {
        on_select.run(selection);
        dialog.close();
    });

    view! {
        <DialogSheet
            close_label=t_string!(i18n, common.close)
            title=t_string!(i18n, command_palette.choose_first_entry)
            description=t_string!(i18n, command_palette.choose_first_entry_description)
            presentation=DialogSheetPresentation::Floating
        >
            <div class="terminal-menu-form-root">
                <TerminalActionChoices
                    actions
                    actions_resource
                    unavailable_targets=Signal::derive(Vec::new)
                    selected_target
                    on_select=select
                />
            </div>
        </DialogSheet>
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::TerminalBuiltInAction;

    use super::*;

    #[test]
    fn form_adapter_reads_and_writes_every_control() {
        let selection = (
            TerminalActionId::try_new(TerminalBuiltInAction::CycleTheme as i64 + 100).unwrap(),
            "Cycle theme".to_owned(),
        );
        let mut form = CommandPaletteMenuFormValues::default_values();
        for (field, value) in [
            (LABEL_FIELD, FieldValue::from("Tools")),
            (ICON_FIELD, FieldValue::from("folder-tree")),
        ] {
            form.set_field_value(field, value.clone());
            assert_eq!(form.get_field_value(field), value);
        }

        let first_entry = CommandPaletteMenuFormFirstEntry::new(selection.clone()).field_value();
        form.set_field_value(FIRST_ENTRY_FIELD, first_entry.clone());

        assert_eq!(form.get_field_value(FIRST_ENTRY_FIELD), first_entry);
        assert_eq!(form.first_entry(), Some(selection));
    }

    #[test]
    fn form_values_require_a_first_entry_and_build_a_valid_menu() {
        let mut form = CommandPaletteMenuFormValues {
            label: "Tools".to_owned(),
            ..CommandPaletteMenuFormValues::default_values()
        };
        let errors = form.validated().unwrap_err();
        assert!(errors.has_field_error(FIRST_ENTRY_FIELD));

        form.first_entry = Some(CommandPaletteMenuFormFirstEntry::new((
            TerminalActionId::try_new(TerminalBuiltInAction::CycleTheme as i64 + 100).unwrap(),
            "Cycle theme".to_owned(),
        )));
        let menu = form.validated().unwrap();

        assert_eq!(menu.label.as_ref(), "Tools");
        assert_eq!(menu.icon.as_ref(), "folder-tree");

        let label = "x".repeat(64);
        form.label = format!("  {label}  ");
        assert_eq!(form.validated().unwrap().label.as_ref(), label);
        form.label = "x".repeat(65);
        assert!(form.validated().unwrap_err().has_field_error(LABEL_FIELD));
    }
}
