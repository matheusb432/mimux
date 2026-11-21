use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::{list_terminal_actions_error_message, use_i18n};
use mimux_models::{
    TerminalAction, TerminalActionCatalog, TerminalActionDefinition, TerminalActionId,
};
use mimux_ui_contracts::test_ids;

use crate::{
    shared::{
        grpc::{RequestError, report_request_error},
        ui::{
            button::{Button, ButtonSize, ButtonVariant},
            card::Card,
            chevron::Chevron,
            dialog::{DialogSheet, DialogSheetPresentation},
            icon_tile::{IconTile, IconTileSize},
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            settings_row::SettingsRow,
            status_state::{StatusState, StatusStateVariant},
            text_input::{TextInput, TextInputType},
        },
    },
    views::terminal::terminal_actions::{
        api::query::invalidate_terminal_action_queries, terminal_action_presentation,
    },
};

/// Presents a searchable shared-action chooser followed by options that create new entries.
#[component]
pub(crate) fn TerminalActionChooserSheet(
    #[prop(into)] title: String,
    #[prop(into)] description: String,
    actions: Signal<Vec<TerminalAction>>,
    actions_resource: LocalResource<Result<TerminalActionCatalog, RequestError>>,
    unavailable_targets: Signal<Vec<TerminalActionId>>,
    on_select: Callback<(TerminalActionId, String)>,
    on_create_action: Callback<()>,
    /// Shares the search query with `leading_choices`.
    #[prop(optional)]
    query: Option<RwSignal<String>>,
    /// Choices listed between the search field and the shared actions.
    #[prop(optional, into)]
    leading_choices: ViewFn,
    /// Options listed after the shared-action creation option.
    #[prop(optional, into)]
    create_options: ViewFn,
) -> impl IntoView {
    let i18n = use_i18n();
    let query = query.unwrap_or_else(|| RwSignal::new(String::new()));

    view! {
        <DialogSheet
            close_label=t_string!(i18n, common.close)
            title
            description
            presentation=DialogSheetPresentation::Floating
        >
            <div class="terminal-action-chooser">
                <TerminalActionSearch query />
                {leading_choices.run()}
                <TerminalActionChoices
                    actions
                    actions_resource
                    unavailable_targets
                    selected_target=Signal::derive(|| None)
                    on_select
                    query
                />
                <CreateOptions on_create_action create_options=create_options.clone() />
            </div>
        </DialogSheet>
    }
}

#[component]
fn CreateOptions(on_create_action: Callback<()>, create_options: ViewFn) -> impl IntoView {
    let i18n = use_i18n();

    view! {
        <p class="profile-editor-section-label terminal-action-chooser-title">
            {move || t_string!(i18n, command_palette.create_new)}
        </p>
        <Card>
            <CreateSharedActionOption on_click=on_create_action />
            {create_options.run()}
        </Card>
    }
}

#[component]
fn CreateSharedActionOption(on_click: Callback<()>) -> impl IntoView {
    let i18n = use_i18n();

    view! {
        <SettingsRow test_id=test_ids::TERMINAL_ACTION_CREATE_TRIGGER.value() on_click>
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
    actions_resource: LocalResource<Result<TerminalActionCatalog, RequestError>>,
    unavailable_targets: Signal<Vec<TerminalActionId>>,
    selected_target: Signal<Option<TerminalActionId>>,
    on_select: Callback<(TerminalActionId, String)>,
    #[prop(optional)] query: Option<RwSignal<String>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let own_search = query.is_none();
    let query = query.unwrap_or_else(|| RwSignal::new(String::new()));
    let matching = Memo::new(move |_| {
        let query = query.with(|query| ChooserQuery::new(query));
        let locale = i18n.get_locale();
        actions
            .get()
            .into_iter()
            .filter(|action| query.matches_action(action, locale))
            .collect::<Vec<_>>()
    });
    let actions_by_availability = Memo::new(move |_| {
        unavailable_targets.with(|unavailable| {
            matching
                .get()
                .into_iter()
                .partition::<Vec<_>, _>(|action| !unavailable.contains(&action.id()))
        })
    });
    let available =
        Signal::derive(move || actions_by_availability.with(|(available, _)| available.clone()));
    let added = Signal::derive(move || actions_by_availability.with(|(_, added)| added.clone()));
    let render_action = move |action| view! { <SharedActionOption action unavailable_targets selected_target on_select /> };

    view! {
        {own_search.then(|| view! { <TerminalActionSearch query /> })}
        <p class="terminal-action-section-title terminal-action-library-title">
            {move || t_string!(i18n, terminal_editor.available_actions)}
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
                view! {
                    <TerminalActionsLoadFailure detail=terminal_actions_error_detail(
                        &error,
                        i18n.get_locale(),
                    ) />
                }
                    .into_any()
            }
            Some(Ok(loaded_actions)) if loaded_actions.supported().is_empty() => {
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
                            each=move || available.get()
                            key=TerminalAction::id
                            children=render_action
                        />
                    </Card>
                    <Show when=move || matching.with(Vec::is_empty)>
                        <p class="terminal-action-empty">
                            {t_string!(i18n, terminal_editor.no_matches)}
                        </p>
                    </Show>
                    <Show when=move || {
                        actions_by_availability.with(|(_, added)| !added.is_empty())
                    }>
                        <details class="terminal-actions-added">
                            <summary>
                                {t_string!(i18n, terminal_editor.already_added)} " ("
                                {move || actions_by_availability.with(|(_, added)| added.len())}")"
                            </summary>
                            <Card>
                                <For
                                    each=move || added.get()
                                    key=TerminalAction::id
                                    children=render_action
                                />
                            </Card>
                        </details>
                    </Show>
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
    let disabled = Signal::derive(move || {
        unavailable_targets.with(|unavailable| unavailable.contains(&target.get_value()))
    });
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
                <span>
                    {configured_label
                        .get_value()
                        .filter(|value| !value.is_empty())
                        .unwrap_or_else(|| label.get_value())}
                </span>
                <span>{detail}</span>
            </ListItemText>
            <Chevron />
        </SettingsRow>
    }
}

#[component]
pub(crate) fn TerminalActionSearch(query: RwSignal<String>) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div class="terminal-action-search">
            <TextInput
                value=query
                input_type=TextInputType::Search
                aria_label=t_string!(i18n, terminal_editor.search_actions)
                placeholder=t_string!(i18n, terminal_editor.search_actions)
                on_input=Callback::new(move |value| query.set(value))
            />
        </div>
    }
}

pub(in crate::views::terminal) struct ChooserQuery(String);

impl ChooserQuery {
    pub(in crate::views::terminal) fn new(query: &str) -> Self {
        Self(query.trim().to_lowercase())
    }

    pub(in crate::views::terminal) fn matches_action(
        &self,
        action: &TerminalAction,
        locale: mimux_i18n::Locale,
    ) -> bool {
        if self.0.is_empty() {
            return true;
        }
        let presentation = terminal_action_presentation(locale, action);
        self.matches_entry(&presentation.label, &presentation.detail)
    }

    pub(in crate::views::terminal) fn matches_entry(&self, label: &str, detail: &str) -> bool {
        self.0.is_empty()
            || label.to_lowercase().contains(&self.0)
            || detail.to_lowercase().contains(&self.0)
    }
}

#[component]
pub(crate) fn TerminalActionsLoadFailure(detail: String) -> impl IntoView {
    let i18n = use_i18n();
    let action: Children = Box::new(move || {
        view! {
            <Button
                variant=ButtonVariant::AccentSubtle
                size=ButtonSize::Compact
                on_click=Callback::new(move |()| invalidate_terminal_action_queries())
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
}

pub(crate) fn terminal_actions_error_detail(
    error: &RequestError,
    locale: mimux_i18n::Locale,
) -> String {
    report_request_error(
        "listing terminal actions failed",
        locale,
        error,
        list_terminal_actions_error_message,
    )
}

#[cfg(test)]
mod tests {
    use super::ChooserQuery;

    #[test]
    fn chooser_query_matches_label_or_detail_ignoring_case_and_padding() {
        assert!(ChooserQuery::new("  ").matches_entry("Paste", "Clipboard"));
        assert!(ChooserQuery::new(" PAS ").matches_entry("Paste", "Clipboard"));
        assert!(ChooserQuery::new("board").matches_entry("Paste", "Clipboard"));
        assert!(!ChooserQuery::new("copy").matches_entry("Paste", "Clipboard"));
    }
}
