use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::TerminalAction;
use mimux_ui_contracts::test_ids;

use super::catalog_tour;
use crate::{
    app::application_navigation::use_app_navigation,
    shared::ui::{
        app_bar::AppBar,
        card::Card,
        chevron::Chevron,
        eyebrow::Eyebrow,
        icon_button::IconButton,
        icon_tile::{IconTile, IconTileSize},
        list_item_text::ListItemText,
        lucide_icon::LucideIcon,
        screen::Screen,
        screen_body::{ScreenBody, ScreenBodyPresentation},
        settings_row::SettingsRow,
        status_state::{StatusState, StatusStateVariant},
    },
    views::terminal::terminal_actions::{
        api::query::use_list_terminal_actions, terminal_action_presentation,
    },
};

#[component]
pub(crate) fn TerminalActionCatalogView() -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let actions_resource = use_list_terminal_actions();
    let query = RwSignal::new(String::new());

    view! {
        <Screen>
            <AppBar
                title=t_string!(i18n, shared_actions.title)
                back_label=t_string!(i18n, terminal_layouts.back_to_layout)
                on_back=Callback::new(move |()| navigation.settings.terminal_layout_settings())
                guide=catalog_tour::ACTION_CATALOG_TOUR
            >
                <IconButton
                    attr:data-tour=catalog_tour::CREATE_ANCHOR.value()
                    test_id=test_ids::TERMINAL_ACTION_CATALOG_CREATE.value()
                    aria_label=t_string!(i18n, shared_actions.new_action)
                    on_click=Callback::new(move |()| {
                        navigation.settings.terminal_action_create();
                    })
                >
                    <LucideIcon icon=icondata::LuPlus size=20 />
                </IconButton>
            </AppBar>
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <Eyebrow>{move || t_string!(i18n, shared_actions.catalog)}</Eyebrow>
                <crate::views::terminal::ui::action_chooser::TerminalActionSearch
                    attr:data-tour=catalog_tour::SEARCH_ANCHOR.value()
                    query
                />
                <Transition fallback=move || {
                    view! {
                        <StatusState
                            message=t_string!(i18n, shared_actions.loading)
                            variant=StatusStateVariant::Loading
                        />
                    }
                }>
                    {move || match actions_resource.get() {
                        None => ().into_any(),
                        Some(Err(error)) => {
                            view! {
                                <crate::views::terminal::ui::action_chooser::TerminalActionsLoadFailure detail=crate::views::terminal::ui::action_chooser::terminal_actions_error_detail(
                                    &error,
                                    i18n.get_locale(),
                                ) />
                            }
                                .into_any()
                        }
                        Some(Ok(actions)) if actions.supported().is_empty() => {
                            view! {
                                <StatusState
                                    message=t_string!(i18n, shared_actions.empty)
                                    detail=Some(
                                        t_string!(i18n, shared_actions.empty_hint).to_owned(),
                                    )
                                    variant=StatusStateVariant::Empty
                                />
                            }
                                .into_any()
                        }
                        Some(Ok(actions)) => {
                            let query = query
                                .with(|query| {
                                    crate::views::terminal::ui::action_chooser::ChooserQuery::new(
                                        query,
                                    )
                                });
                            let locale = i18n.get_locale();
                            let actions = actions
                                .into_supported()
                                .into_iter()
                                .filter(|action| query.matches_action(action, locale))
                                .collect::<Vec<_>>();
                            let empty = actions.is_empty();
                            view! {
                                <Card attr:data-tour=catalog_tour::LIST_ANCHOR
                                    .value()>
                                    {actions
                                        .into_iter()
                                        .map(|action| view! { <ActionCatalogRow action /> })
                                        .collect_view()}
                                </Card>
                                {empty
                                    .then(|| {
                                        view! {
                                            <StatusState
                                                message=t_string!(i18n, terminal_editor.no_matches)
                                                variant=StatusStateVariant::Empty
                                            />
                                        }
                                    })}
                            }
                                .into_any()
                        }
                    }}
                </Transition>
            </ScreenBody>
        </Screen>
    }
}

#[component]
fn ActionCatalogRow(action: TerminalAction) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let action_id = action.id();
    let presentation = terminal_action_presentation(i18n.get_locale(), &action);
    let label = presentation.label;
    let detail = presentation.detail;
    let icon = presentation.icon;
    let color = presentation.color;

    view! {
        <SettingsRow
            test_id=test_ids::terminal_action_catalog_row(*action_id.as_ref())
            aria_label=label.clone()
            on_click=Callback::new(move |()| navigation.settings.terminal_action(action_id))
        >
            <IconTile size=IconTileSize::Compact>
                <LucideIcon icon color size=18 />
            </IconTile>
            <ListItemText>
                <span>{label}</span>
                <span>{detail}</span>
            </ListItemText>
            <Chevron />
        </SettingsRow>
    }
}
