use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{
    TerminalActionId,
    terminal_controls::{TERMINAL_CONTROLS_MAX, TerminalControlTarget, TerminalControlWidget},
};
use mimux_ui_contracts::test_ids;

use super::state::Workspace;
use crate::{
    shared::ui::{
        arrow_keys::ArrowKeysPreview,
        card::Card,
        chevron::Chevron,
        dialog::{DialogRoot, DialogSheet, DialogSheetPresentation},
        icon_button::IconButton,
        icon_tile::{IconTile, IconTileSize},
        list_item_text::ListItemText,
        lucide_icon::LucideIcon,
        settings_row::SettingsRow,
    },
    views::terminal::ui::{
        action_chooser::{CreateSharedActionOption, TerminalActionChoices},
        shared_action_dialog::ActionDialogRequest,
    },
};

#[component]
pub(super) fn ControlLibrary(workspace: Workspace) -> impl IntoView {
    let i18n = use_i18n();
    let open = RwSignal::new(false);
    let actions = Signal::derive(move || {
        workspace
            .actions()
            .get()
            .and_then(Result::ok)
            .unwrap_or_default()
    });
    let unavailable_actions = Signal::derive(move || {
        workspace
            .variant()
            .placements()
            .iter()
            .filter_map(|placement| match placement.target() {
                TerminalControlTarget::Action(target) => Some(target),
                TerminalControlTarget::Widget(_) => None,
            })
            .collect::<Vec<_>>()
    });
    let select_action = Callback::new(move |(target, _): (TerminalActionId, String)| {
        workspace.add(TerminalControlTarget::Action(target));
        open.set(false);
    });
    let create_action = Callback::new(move |()| {
        open.set(false);
        workspace
            .action_request()
            .set(Some(ActionDialogRequest::Create));
    });

    view! {
        <IconButton
            aria_label=t_string!(i18n, floating_controls.add_control)
            aria_expanded=Signal::derive(move || open.get())
            disabled=Signal::derive(move || {
                workspace.variant().placements().len() >= TERMINAL_CONTROLS_MAX
                    || workspace.preview.get()
            })
            on_click=Callback::new(move |()| open.set(true))
        >
            <LucideIcon icon=icondata::LuPlus size=20 />
        </IconButton>
        <DialogRoot open>
            <DialogSheet
                title=t_string!(i18n, floating_controls.add_title)
                description=t_string!(i18n, floating_controls.add_hint)
                close_label=t_string!(i18n, common.close)
                presentation=DialogSheetPresentation::Floating
            >
                <div class="min-w-0">
                    <p class="profile-editor-section-label mb-2">
                        {move || t_string!(i18n, command_palette.create_new)}
                    </p>
                    <Card>
                        <CreateSharedActionOption
                            on_click=create_action
                            test_id=test_ids::TERMINAL_ACTION_CREATE_TRIGGER.value()
                        />
                    </Card>
                    <p class="terminal-action-section-title mb-2 mt-4">
                        {move || t_string!(i18n, floating_controls.title)}
                    </p>
                    <Card>
                        <ControlWidgetChoices workspace open />
                    </Card>
                    <TerminalActionChoices
                        actions
                        actions_resource=workspace.actions()
                        unavailable_targets=unavailable_actions
                        selected_target=Signal::derive(|| None)
                        on_select=select_action
                    />
                </div>
            </DialogSheet>
        </DialogRoot>
    }
}

#[component]
fn ControlWidgetChoices(workspace: Workspace, open: RwSignal<bool>) -> impl IntoView {
    view! {
        <For
            each=move || TerminalControlWidget::ALL
            key=|widget| *widget
            children=move |widget| {
                let target = TerminalControlTarget::Widget(widget);
                let item = workspace.presentation(target);
                let label = StoredValue::new(item.label);
                let detail = StoredValue::new(item.detail);
                let preview = match widget {
                    TerminalControlWidget::ArrowKeys => view! { <ArrowKeysPreview /> }.into_any(),
                    _ => {
                        view! {
                            <IconTile size=IconTileSize::Compact>
                                <LucideIcon icon=item.icon color=item.color size=18 />
                            </IconTile>
                        }
                            .into_any()
                    }
                };
                view! {
                    <SettingsRow
                        aria_label=label.get_value()
                        disabled=Signal::derive(move || workspace.variant().contains(target))
                        on_click=Callback::new(move |()| {
                            workspace.add(target);
                            open.set(false);
                        })
                    >
                        {preview}
                        <ListItemText>
                            <span>{label.get_value()}</span>
                            <Show when=move || !detail.get_value().is_empty()>
                                <span>{detail.get_value()}</span>
                            </Show>
                        </ListItemText>
                        <Chevron />
                    </SettingsRow>
                }
            }
        />
    }
}
