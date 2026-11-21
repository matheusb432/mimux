use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{
    TerminalActionId,
    terminal_controls::{TERMINAL_CONTROLS_MAX, TerminalControlTarget, TerminalControlWidget},
};

use super::state::Workspace;
use crate::{
    shared::ui::{
        card::Card,
        chevron::Chevron,
        dialog::DialogRoot,
        icon_button::IconButton,
        icon_tile::{IconTile, IconTileSize},
        list_item_text::ListItemText,
        lucide_icon::LucideIcon,
        settings_row::SettingsRow,
    },
    views::terminal::ui::{
        action_chooser::{ChooserQuery, TerminalActionChooserSheet},
        shared_action_dialog::ActionDialogRequest,
    },
};

#[component]
pub(super) fn ControlLibrary(workspace: Workspace) -> impl IntoView {
    let i18n = use_i18n();
    let open = RwSignal::new(false);
    let query = RwSignal::new(String::new());
    let actions = Signal::derive(move || {
        workspace
            .actions()
            .get()
            .and_then(Result::ok)
            .map_or_default(mimux_models::TerminalActionCatalog::into_supported)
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
            <TerminalActionChooserSheet
                title=t_string!(i18n, floating_controls.add_title)
                description=t_string!(i18n, floating_controls.add_hint)
                actions
                actions_resource=workspace.actions()
                unavailable_targets=unavailable_actions
                on_select=select_action
                on_create_action=create_action
                query
                leading_choices=ViewFn::from(move || {
                    view! {
                        <p class="terminal-action-section-title terminal-action-library-title">
                            {move || t_string!(i18n, floating_controls.title)}
                        </p>
                        <Card>
                            <ControlWidgetChoices workspace open query />
                        </Card>
                    }
                })
            />
        </DialogRoot>
    }
}

#[component]
fn ControlWidgetChoices(
    workspace: Workspace,
    open: RwSignal<bool>,
    query: RwSignal<String>,
) -> impl IntoView {
    view! {
        <For
            each=move || {
                let query = query.with(|query| ChooserQuery::new(query));
                let mut widgets = TerminalControlWidget::ALL
                    .into_iter()
                    .filter(|widget| {
                        let item = workspace.presentation(TerminalControlTarget::Widget(*widget));
                        query.matches_entry(&item.label, &item.detail)
                    })
                    .collect::<Vec<_>>();
                widgets
                    .sort_by_key(|widget| {
                        workspace.variant().contains(TerminalControlTarget::Widget(*widget))
                    });
                widgets
            }
            key=|widget| *widget
            children=move |widget| {
                let target = TerminalControlTarget::Widget(widget);
                let item = workspace.presentation(target);
                let label = StoredValue::new(item.label);
                let detail = StoredValue::new(item.detail);
                view! {
                    <SettingsRow
                        aria_label=label.get_value()
                        disabled=Signal::derive(move || workspace.variant().contains(target))
                        on_click=Callback::new(move |()| {
                            workspace.add(target);
                            open.set(false);
                        })
                    >
                        <IconTile size=IconTileSize::Compact>
                            <LucideIcon icon=item.icon color=item.color size=18 />
                        </IconTile>
                        <ListItemText>
                            <span>{label.get_value()}</span>
                            <Show when=move || workspace.variant().contains(target)>
                                <span>
                                    {leptos_i18n::td_string!(
                                        workspace.locale.get(), terminal_editor.already_added
                                    )}
                                </span>
                            </Show>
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
