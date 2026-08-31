use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    CmdPaletteAction, CmdPaletteIcon, CmdPaletteItemLabel, CmdPaletteMenuTarget,
    TerminalActionTarget,
};
use mimux_ui_contracts::test_ids;

use super::CommandPaletteEditorState;
use crate::{
    entities::terminal_actions::{
        action_chooser::TerminalActionChoices,
        item_fields::{
            CommandPaletteItemConfiguration, CommandPaletteItemFields, item_label_error,
        },
    },
    shared::{
        grpc::RequestError,
        ui::{
            button::{Button, ButtonType, ButtonVariant},
            dialog::{
                DialogActions, DialogActionsPresentation, DialogCloseButton, DialogRoot,
                DialogSheet, DialogSheetPresentation, DialogTrigger, DialogTriggerPresentation,
                use_dialog_control,
            },
            lucide_icon::LucideIcon,
        },
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct NewCommandPaletteMenu {
    label: CmdPaletteItemLabel,
    icon: CmdPaletteIcon,
    first_target: CmdPaletteMenuTarget,
}

impl NewCommandPaletteMenu {
    fn try_new(
        label: &str,
        icon_id: &str,
        first_target: Option<TerminalActionTarget>,
    ) -> Result<Self, NewCommandPaletteMenuError> {
        let item = CommandPaletteItemConfiguration::try_new(label, icon_id)
            .map_err(|_| NewCommandPaletteMenuError::InvalidItem)?;
        let first_target = CmdPaletteMenuTarget::Action(
            first_target.ok_or(NewCommandPaletteMenuError::MissingFirstTarget)?,
        );
        let (label, icon) = item.into_parts();
        Ok(Self {
            label,
            icon,
            first_target,
        })
    }

    pub(super) fn into_parts(self) -> (CmdPaletteItemLabel, CmdPaletteIcon, CmdPaletteMenuTarget) {
        (self.label, self.icon, self.first_target)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NewCommandPaletteMenuError {
    InvalidItem,
    MissingFirstTarget,
}

#[component]
pub(super) fn CommandPaletteMenuForm(
    state: CommandPaletteEditorState,
    actions: Signal<Vec<CmdPaletteAction>>,
    actions_resource: LocalResource<Result<Vec<CmdPaletteAction>, RequestError>>,
    on_cancel: Callback<()>,
    on_submit: Callback<NewCommandPaletteMenu>,
) -> impl IntoView {
    let i18n = use_i18n();
    let label = RwSignal::new(String::new());
    let icon_id = RwSignal::new("folder-tree".to_owned());
    let first_entry = RwSignal::new(None::<(TerminalActionTarget, String)>);
    let label_error =
        Signal::derive(move || submenu_label_error(state, i18n.get_locale(), &label.get()));
    let submit_disabled = Signal::derive(move || {
        submenu_label_exists(state, &label.get())
            || NewCommandPaletteMenu::try_new(
                &label.get(),
                &icon_id.get(),
                first_entry.get().map(|(target, _)| target),
            )
            .is_err()
    });
    let submit = Callback::new(move |()| {
        if let Ok(menu) = NewCommandPaletteMenu::try_new(
            &label.get_untracked(),
            &icon_id.get_untracked(),
            first_entry.get_untracked().map(|(target, _)| target),
        ) {
            on_submit.run(menu);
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
            <div class="min-h-0 flex-1 overflow-y-auto px-3 py-3">
                <p class="rounded-xl border border-line bg-surface px-3 py-2 text-xs leading-relaxed text-dim">
                    {move || t_string!(i18n, command_palette.submenu_notice)}
                </p>

                <CommandPaletteItemFields
                    label
                    icon_id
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

                <div class="mt-4">
                    <p class="mb-2 text-xs font-bold uppercase tracking-overline text-faint">
                        {move || t_string!(i18n, command_palette.first_entry)}
                    </p>
                    <FirstEntryPicker actions actions_resource first_entry />
                    <p class="mx-1 mt-2 text-xs text-dim">
                        {move || t_string!(i18n, command_palette.first_entry_hint)}
                    </p>
                </div>
            </div>

            <div class="grid shrink-0 grid-cols-2 gap-2 border-t border-line bg-surface px-3 py-3">
                <Button variant=ButtonVariant::Secondary on_click=on_cancel>
                    {move || t_string!(i18n, common.cancel)}
                </Button>
                <Button
                    button_type=ButtonType::Submit
                    test_id=test_ids::COMMAND_PALETTE_SUBMENU_SUBMIT.value()
                    disabled=submit_disabled
                >
                    {move || t_string!(i18n, command_palette.create_submenu)}
                </Button>
            </div>
        </form>
    }
}

fn submenu_label_error(
    state: CommandPaletteEditorState,
    locale: Locale,
    value: &str,
) -> Option<String> {
    let validation_error = item_label_error(
        locale,
        value,
        |locale| td_string!(locale, command_palette.menu_label_invalid).to_owned(),
        |locale| td_string!(locale, command_palette.menu_label_too_long).to_owned(),
    );
    if validation_error.is_some() {
        return validation_error;
    }
    submenu_label_exists(state, value)
        .then(|| td_string!(locale, command_palette.menu_label_duplicate).to_owned())
}

fn submenu_label_exists(state: CommandPaletteEditorState, value: &str) -> bool {
    let Ok(label) = CmdPaletteItemLabel::try_new(value) else {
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
    actions: Signal<Vec<CmdPaletteAction>>,
    actions_resource: LocalResource<Result<Vec<CmdPaletteAction>, RequestError>>,
    first_entry: RwSignal<Option<(TerminalActionTarget, String)>>,
) -> impl IntoView {
    let i18n = use_i18n();

    view! {
        <DialogRoot>
            <DialogTrigger
                presentation=DialogTriggerPresentation::FullWidthDashed
                test_id=test_ids::COMMAND_PALETTE_SUBMENU_FIRST_ENTRY.value()
            >
                <span class="flex items-center justify-center gap-2">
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
            <FirstEntryPickerSheet actions actions_resource first_entry />
        </DialogRoot>
    }
}

#[component]
fn FirstEntryPickerSheet(
    actions: Signal<Vec<CmdPaletteAction>>,
    actions_resource: LocalResource<Result<Vec<CmdPaletteAction>, RequestError>>,
    first_entry: RwSignal<Option<(TerminalActionTarget, String)>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let dialog = use_dialog_control();
    let selected_target = Signal::derive(move || first_entry.get().map(|(target, _)| target));
    let select = Callback::new(move |selection| {
        first_entry.set(Some(selection));
        dialog.close();
    });

    view! {
        <DialogSheet
            title=t_string!(i18n, command_palette.choose_first_entry)
            description=t_string!(i18n, command_palette.choose_first_entry_description)
            presentation=DialogSheetPresentation::Floating
        >
            <div class="min-h-0 flex-1 overflow-y-auto px-4 py-3">
                <TerminalActionChoices
                    actions
                    actions_resource
                    unavailable_targets=Signal::derive(Vec::new)
                    selected_target
                    on_select=select
                />
            </div>
            <DialogActions presentation=DialogActionsPresentation::Sheet>
                <DialogCloseButton>{move || t_string!(i18n, common.cancel)}</DialogCloseButton>
            </DialogActions>
        </DialogSheet>
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::TerminalBuiltInAction;

    use super::*;

    #[test]
    fn a_new_menu_requires_a_valid_item_and_first_entry() {
        assert_eq!(
            NewCommandPaletteMenu::try_new("Tools", "folder-tree", None),
            Err(NewCommandPaletteMenuError::MissingFirstTarget)
        );

        let menu = NewCommandPaletteMenu::try_new(
            "Tools",
            "folder-tree",
            Some(TerminalActionTarget::BuiltIn(
                TerminalBuiltInAction::CycleTheme,
            )),
        )
        .unwrap();

        assert_eq!(menu.label.as_ref(), "Tools");
        assert_eq!(menu.icon.as_ref(), "folder-tree");
    }
}
