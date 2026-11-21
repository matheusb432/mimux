use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    CmdPaletteMenuTarget, TerminalAction, TerminalActionCatalog, TerminalActionIcon,
    TerminalActionId, TerminalActionLabel,
};
use mimux_ui_contracts::test_ids;

use super::CommandPaletteEditorState;
use crate::{
    shared::{
        field_errors::FieldErrors,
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MenuFormField {
    Label,
    Icon,
    FirstEntry,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MenuFormError {
    InvalidLabel,
    LabelTooLong,
    InvalidIcon,
    MissingFirstEntry,
}

type MenuFormErrors = FieldErrors<MenuFormField, MenuFormError>;

#[derive(Clone, Debug, PartialEq)]
struct CommandPaletteMenuFormValues {
    label: String,
    icon_id: String,
    first_entry: Option<(TerminalActionId, String)>,
}

impl CommandPaletteMenuFormValues {
    fn new() -> Self {
        Self {
            label: String::new(),
            icon_id: "folder-tree".to_owned(),
            first_entry: None,
        }
    }

    fn label_input(&self) -> &str {
        &self.label
    }

    fn icon_id_input(&self) -> &str {
        &self.icon_id
    }

    fn first_entry(&self) -> Option<(TerminalActionId, String)> {
        self.first_entry.clone()
    }

    fn validated(&self) -> Result<NewCommandPaletteMenu, MenuFormErrors> {
        let mut errors = FieldErrors::new();
        let item = match CommandPaletteItemConfiguration::try_new(
            self.label.clone(),
            self.icon_id.clone(),
        ) {
            Ok(item) => Some(item),
            Err(CommandPaletteItemConfigurationError::InvalidLabel) => {
                errors.add(MenuFormField::Label, MenuFormError::InvalidLabel);
                None
            }
            Err(CommandPaletteItemConfigurationError::LabelTooLong) => {
                errors.add(MenuFormField::Label, MenuFormError::LabelTooLong);
                None
            }
            Err(CommandPaletteItemConfigurationError::InvalidIcon) => {
                errors.add(MenuFormField::Icon, MenuFormError::InvalidIcon);
                None
            }
        };
        let first_target = self
            .first_entry
            .as_ref()
            .map(|(target, _)| CmdPaletteMenuTarget::Action(*target));
        if first_target.is_none() {
            errors.add(MenuFormField::FirstEntry, MenuFormError::MissingFirstEntry);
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

    fn validation_errors(&self) -> MenuFormErrors {
        self.validated().err().unwrap_or_default()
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
    actions_resource: LocalResource<Result<TerminalActionCatalog, RequestError>>,
    submit_disabled: RwSignal<bool>,
    on_submit: Callback<NewCommandPaletteMenu>,
) -> impl IntoView {
    let i18n = use_i18n();
    let values = RwSignal::new(CommandPaletteMenuFormValues::new());
    let errors = Memo::new(move |_| values.with(CommandPaletteMenuFormValues::validation_errors));
    let form_dirty = Memo::new(move |_| values.get() != CommandPaletteMenuFormValues::new());
    use_unsaved_changes(move || form_dirty.get());
    Effect::new(move |_| dirty.set(form_dirty.get()));
    on_cleanup(move || {
        dirty.try_set(false);
        submit_disabled.try_set(true);
    });
    let label = Signal::derive(move || values.with(|values| values.label_input().to_owned()));
    let icon_id = Signal::derive(move || values.with(|values| values.icon_id_input().to_owned()));
    let first_entry =
        Signal::derive(move || values.with(CommandPaletteMenuFormValues::first_entry));
    let locale = Signal::derive(move || i18n.get_locale());
    let label_error = submenu_label_error(state, errors, locale, label);
    let form_valid = Memo::new(move |_| errors.with(MenuFormErrors::is_empty));
    Effect::new(move |_| {
        submit_disabled.set(!form_valid.get() || submenu_label_exists(state, &label.get()));
    });
    let submit = Callback::new(move |()| {
        if submit_disabled.get_untracked() {
            return;
        }
        let Ok(menu) = values.with_untracked(CommandPaletteMenuFormValues::validated) else {
            return;
        };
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
                            values.update(|values| values.label = value);
                        })
                        on_icon_change=Callback::new(move |value| {
                            values.update(|values| values.icon_id = value);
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
                                values.update(|values| values.first_entry = Some(selection));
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
    errors: Memo<MenuFormErrors>,
    locale: Signal<Locale>,
    label: Signal<String>,
) -> Signal<Option<String>> {
    Signal::derive(move || {
        let value = label.get();
        let validation_error = errors.with(|errors| {
            errors.for_field(MenuFormField::Label).find_map(|error| {
                submenu_label_validation_error_message(locale.get(), &value, *error)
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
    error: MenuFormError,
) -> Option<String> {
    let message = match error {
        MenuFormError::InvalidLabel if !value.trim().is_empty() => {
            td_string!(locale, command_palette.menu_label_invalid)
        }
        MenuFormError::LabelTooLong => td_string!(locale, command_palette.menu_label_too_long),
        MenuFormError::InvalidLabel
        | MenuFormError::InvalidIcon
        | MenuFormError::MissingFirstEntry => return None,
    };
    Some(message.to_owned())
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
    actions_resource: LocalResource<Result<TerminalActionCatalog, RequestError>>,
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
    actions_resource: LocalResource<Result<TerminalActionCatalog, RequestError>>,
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
    fn form_values_require_a_first_entry_and_build_a_valid_menu() {
        let mut form = CommandPaletteMenuFormValues {
            label: "Tools".to_owned(),
            ..CommandPaletteMenuFormValues::new()
        };
        let errors = form.validated().unwrap_err();
        assert!(errors.has(MenuFormField::FirstEntry));

        form.first_entry = Some((
            TerminalActionId::try_new(TerminalBuiltInAction::CycleTheme as i64 + 100).unwrap(),
            "Cycle theme".to_owned(),
        ));
        let menu = form.validated().unwrap();

        assert_eq!(menu.label.as_ref(), "Tools");
        assert_eq!(menu.icon.as_ref(), "folder-tree");

        let label = "x".repeat(64);
        form.label = format!("  {label}  ");
        assert_eq!(form.validated().unwrap().label.as_ref(), label);
        form.label = "x".repeat(65);
        assert!(form.validated().unwrap_err().has(MenuFormField::Label));
    }
}
