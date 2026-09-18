use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::{list_terminal_actions_error_message, use_i18n};
use mimux_models::{TerminalAction, TerminalActionDefinition, TerminalActionId};
use mimux_ui_contracts::test_ids;

use crate::{
    shared::{
        grpc::{RequestError, report_request_error},
        ui::{
            button::{Button, ButtonSize, ButtonVariant},
            card::Card,
            chevron::Chevron,
            icon_tile::{IconTile, IconTileSize},
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            settings_row::SettingsRow,
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::terminal::terminal_actions::{
        api::query::invalidate_terminal_action_queries, terminal_action_presentation,
    },
};

#[component]
pub(crate) fn CreateSharedActionOption(
    on_click: Callback<()>,
    #[prop(into)] test_id: String,
) -> impl IntoView {
    let i18n = use_i18n();

    view! {
        <SettingsRow test_id on_click>
            <IconTile size=IconTileSize::Compact>
                <LucideIcon icon=icondata::LuKeyboard size=18 />
            </IconTile>
            <ListItemText>
                <span>{move || t_string!(i18n, command_palette.create_shared_action)}</span>
                <span>{move || t_string!(i18n, command_palette.create_shared_action_hint)}</span>
            </ListItemText>
            <Chevron />
        </SettingsRow>
    }
}

#[component]
pub(crate) fn TerminalActionChoices(
    actions: Signal<Vec<TerminalAction>>,
    actions_resource: LocalResource<Result<Vec<TerminalAction>, RequestError>>,
    unavailable_targets: Signal<Vec<TerminalActionId>>,
    selected_target: Signal<Option<TerminalActionId>>,
    on_select: Callback<(TerminalActionId, String)>,
) -> impl IntoView {
    let i18n = use_i18n();

    view! {
        <p class="mb-2 mt-4 terminal-action-section-title">
            {move || t_string!(i18n, command_palette.shared_actions)}
        </p>
        {move || match actions_resource.get() {
            None => {
                view! {
                    <StatusState
                        message=t_string!(i18n, command_palette.loading_actions)
                        variant=StatusStateVariant::Loading
                    />
                }
                    .into_any()
            }
            Some(Err(error)) => {
                let detail = report_request_error(
                    "listing terminal actions failed",
                    i18n.get_locale(),
                    &error,
                    list_terminal_actions_error_message,
                );
                let action: Children = Box::new(move || {
                    view! {
                        <Button
                            variant=ButtonVariant::AccentSubtle
                            size=ButtonSize::Compact
                            on_click=Callback::new(move |()| {
                                invalidate_terminal_action_queries();
                            })
                        >
                            {t_string!(i18n, common.retry)}
                        </Button>
                    }
                        .into_any()
                });
                view! {
                    <StatusState
                        message=t_string!(i18n, command_palette.load_actions_failed)
                        detail=Some(detail)
                        action=Some(action)
                        variant=StatusStateVariant::Error
                    />
                }
                    .into_any()
            }
            Some(Ok(loaded_actions)) if loaded_actions.is_empty() => {
                view! {
                    <p class="terminal-action-empty">
                        {t_string!(i18n, command_palette.no_shared_actions)}
                    </p>
                }
                    .into_any()
            }
            Some(Ok(_)) => {
                view! {
                    <Card>
                        <For
                            each=move || actions.get()
                            key=TerminalAction::id
                            children=move |action| {
                                view! {
                                    <SharedActionOption
                                        action
                                        unavailable_targets
                                        selected_target
                                        on_select
                                    />
                                }
                            }
                        />
                    </Card>
                }
                    .into_any()
            }
        }}
    }
}

#[component]
fn SharedActionOption(
    action: TerminalAction,
    unavailable_targets: Signal<Vec<TerminalActionId>>,
    selected_target: Signal<Option<TerminalActionId>>,
    on_select: Callback<(TerminalActionId, String)>,
) -> impl IntoView {
    let i18n = use_i18n();
    let action_id = action.id();
    let target = StoredValue::new(action_id);
    let disabled = Signal::derive(move || unavailable_targets.get().contains(&target.get_value()));
    let selected =
        Signal::derive(move || selected_target.get().as_ref() == Some(&target.get_value()));
    let presentation = terminal_action_presentation(i18n.get_locale(), &action);
    let label = StoredValue::new(presentation.label);
    let configured_label = StoredValue::new(presentation.configured_label);
    let icon = presentation.icon;
    let color = presentation.color;
    let detail = presentation.detail;
    let test_id = match action.definition() {
        TerminalActionDefinition::BuiltIn(action) => {
            test_ids::terminal_action_option(action.as_str())
        }
        _ => test_ids::terminal_action_option(&format!("custom:{action_id}")),
    };

    view! {
        <SettingsRow
            test_id
            disabled
            selected
            aria_label=label.get_value()
            on_click=Callback::new(move |()| {
                on_select.run((target.get_value(), label.get_value()));
            })
        >
            <IconTile size=IconTileSize::Compact>
                <LucideIcon icon color size=18 />
            </IconTile>
            <ListItemText>
                <span>{configured_label.get_value().unwrap_or_default()}</span>
                <span>{detail}</span>
            </ListItemText>
            <Chevron />
        </SettingsRow>
    }
}
