use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::{list_command_palette_actions_error_message, use_i18n};
use mimux_models::CmdPaletteAction;
use mimux_ui_contracts::test_ids;

use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::report_request_error,
        ui::{
            app_bar::AppBar,
            button::{Button, ButtonSize, ButtonVariant},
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
    },
    views::terminal::{
        cmd_pallete::api::query::{
            invalidate_command_palette_action_queries, use_list_command_palette_actions,
        },
        terminal_actions::{
            custom_action_detail, custom_action_display_label, terminal_action_icon,
        },
    },
};

#[component]
pub(crate) fn TerminalActionCatalogView() -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let actions_resource = use_list_command_palette_actions();

    view! {
        <Screen>
            <AppBar
                title=t_string!(i18n, shared_actions.title)
                back_label=t_string!(i18n, shared_actions.back_to_terminal)
                on_back=Callback::new(move |()| navigation.settings.terminal())
            >
                <IconButton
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
                            let detail = report_request_error(
                                "loading shared action catalog failed",
                                i18n.get_locale(),
                                &error,
                                list_command_palette_actions_error_message,
                            );
                            let action: Children = Box::new(move || {
                                view! {
                                    <Button
                                        variant=ButtonVariant::AccentSubtle
                                        size=ButtonSize::Compact
                                        on_click=Callback::new(move |()| {
                                            invalidate_command_palette_action_queries();
                                        })
                                    >
                                        {t_string!(i18n, common.retry)}
                                    </Button>
                                }
                                    .into_any()
                            });
                            view! {
                                <StatusState
                                    message=t_string!(i18n, shared_actions.load_failed)
                                    detail=Some(detail)
                                    action=Some(action)
                                    variant=StatusStateVariant::Error
                                />
                            }
                                .into_any()
                        }
                        Some(Ok(actions)) if actions.is_empty() => {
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
                            view! {
                                <Card>
                                    {actions
                                        .into_iter()
                                        .map(|action| view! { <ActionCatalogRow action /> })
                                        .collect_view()}
                                </Card>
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
fn ActionCatalogRow(action: CmdPaletteAction) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let action_id = action.id();
    let label = custom_action_display_label(action.label(), action.icon().as_ref());
    let detail = custom_action_detail(i18n.get_locale(), action.definition());
    let icon = terminal_action_icon(action.icon().as_ref());
    let color = action.color_override();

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
