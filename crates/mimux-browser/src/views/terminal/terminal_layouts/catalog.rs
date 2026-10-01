use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{
    CmdPaletteMenuPlacementOption,
    terminal_keybar::TerminalKeybar,
    terminal_layout::{TerminalLayout, TerminalLayoutId},
};

use super::{
    api::{use_root_menus, use_terminal_keybars, use_terminal_layouts},
    catalog_tour,
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::RequestError,
        ui::{
            app_bar::{RoutedAppBarConfig, RoutedAppBarController},
            card::Card,
            chevron::Chevron,
            icon_button::IconButton,
            icon_tile::{IconTile, IconTileSize},
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            settings_row::SettingsRow,
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::projects::project_icon_catalog::project_icon_option,
};

#[derive(Clone, Copy)]
enum CatalogKind {
    Layouts,
    Keybars,
    Menus,
}
#[derive(Clone)]
enum CatalogItem {
    Layout(TerminalLayout, TerminalLayoutId),
    Keybar(TerminalKeybar),
    Menu(CmdPaletteMenuPlacementOption),
}
impl CatalogItem {
    fn identity(&self) -> i64 {
        match self {
            Self::Layout(layout, _) => *layout.id().as_ref(),
            Self::Keybar(keybar) => *keybar.id().as_ref(),
            Self::Menu(menu) => *menu.menu_id().as_ref(),
        }
    }
}
#[component]
pub(crate) fn TerminalLayoutsView() -> impl IntoView {
    view! { <SetupCatalog kind=CatalogKind::Layouts /> }
}
#[component]
pub(crate) fn TerminalKeybarsView() -> impl IntoView {
    view! { <SetupCatalog kind=CatalogKind::Keybars /> }
}
#[component]
pub(crate) fn CommandPaletteMenusView() -> impl IntoView {
    view! { <SetupCatalog kind=CatalogKind::Menus /> }
}

#[component]
fn SetupCatalog(kind: CatalogKind) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let (title, create_label, create) = match kind {
        CatalogKind::Layouts => (
            t_string!(i18n, terminal_layouts.layouts),
            t_string!(i18n, terminal_layouts.new_layout),
            Callback::new(move |()| navigation.settings.terminal_layout_create()),
        ),
        CatalogKind::Keybars => (
            t_string!(i18n, terminal_layouts.keybars),
            t_string!(i18n, terminal_layouts.new_keybar),
            Callback::new(move |()| navigation.settings.terminal_keybar_create()),
        ),
        CatalogKind::Menus => (
            t_string!(i18n, terminal_layouts.menus),
            t_string!(i18n, terminal_layouts.new_menu),
            Callback::new(move |()| navigation.settings.command_palette_menu_create()),
        ),
    };
    let items: Signal<Option<Result<Vec<CatalogItem>, RequestError>>> = match kind {
        CatalogKind::Layouts => {
            let resource = use_terminal_layouts();
            Signal::derive(move || {
                resource.get().map(|result| {
                    result.map(|catalog| {
                        catalog
                            .layouts()
                            .iter()
                            .cloned()
                            .map(|layout| CatalogItem::Layout(layout, catalog.default_layout_id()))
                            .collect()
                    })
                })
            })
        }
        CatalogKind::Keybars => {
            let resource = use_terminal_keybars();
            Signal::derive(move || {
                resource.get().map(|result| {
                    result.map(|items| items.into_iter().map(CatalogItem::Keybar).collect())
                })
            })
        }
        CatalogKind::Menus => {
            let resource = use_root_menus();
            Signal::derive(move || {
                resource.get().map(|result| {
                    result.map(|items| items.into_iter().map(CatalogItem::Menu).collect())
                })
            })
        }
    };
    let guide = match kind {
        CatalogKind::Layouts => catalog_tour::LAYOUTS_TOUR,
        CatalogKind::Keybars => catalog_tour::KEYBARS_TOUR,
        CatalogKind::Menus => catalog_tour::MENUS_TOUR,
    };
    RoutedAppBarController::expect().configure(
        RoutedAppBarConfig::new(
            title,
            t_string!(i18n, terminal_layouts.back_to_layout),
            Callback::new(move |()| navigation.settings.terminal_layout_settings()),
        )
        .with_guide(guide)
        .with_action(ViewFn::from(move || {
            view! {
                <IconButton
                    attr:data-tour=catalog_tour::CREATE_ANCHOR.value()
                    aria_label=create_label.to_owned()
                    test_id="terminal-setup-create"
                    on_click=create
                >
                    <LucideIcon icon=icondata::LuPlus size=20 />
                </IconButton>
            }
        })),
    );
    view! {
        <ScreenBody presentation=ScreenBodyPresentation::Settings>
            <Transition fallback=move || {
                view! {
                    <StatusState
                        message=t_string!(i18n, terminal_layouts.loading)
                        variant=StatusStateVariant::Loading
                    />
                }
            }>
                {move || match items.get() {
                    None => ().into_any(),
                    Some(Err(_)) => {
                        view! {
                            <StatusState
                                message=t_string!(i18n, terminal_layouts.load_failed)
                                variant=StatusStateVariant::Error
                            />
                        }
                            .into_any()
                    }
                    Some(Ok(items)) if items.is_empty() => {
                        view! { <StatusState message=t_string!(i18n, terminal_layouts.empty) /> }
                            .into_any()
                    }
                    Some(Ok(items)) => {
                        view! {
                            <Card attr:data-tour=catalog_tour::LIST_ANCHOR.value()>
                                <For each=move || items.clone() key=CatalogItem::identity let:item>
                                    <SetupRow item />
                                </For>
                            </Card>
                        }
                            .into_any()
                    }
                }}
            </Transition>
        </ScreenBody>
    }
}
#[component]
fn SetupRow(item: CatalogItem) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let id = item.identity();
    let (title, icon, color, default, click) = match item {
        CatalogItem::Layout(layout, default) => {
            let configuration = layout.configuration();
            (
                configuration.title().to_string(),
                project_icon_option(configuration.icon().as_ref())
                    .map_or(icondata::LuLayers, |option| option.data),
                Some(configuration.color()),
                layout.id() == default,
                Callback::new(move |()| navigation.settings.terminal_layout(layout.id())),
            )
        }
        CatalogItem::Keybar(keybar) => (
            keybar.title().to_string(),
            icondata::LuKeyboard,
            None,
            false,
            Callback::new(move |()| navigation.settings.terminal_keybar(keybar.id())),
        ),
        CatalogItem::Menu(menu) => (
            menu.label().to_string(),
            icondata::LuCircleDot,
            None,
            false,
            Callback::new(move |()| navigation.settings.command_palette_menu(menu.menu_id())),
        ),
    };
    view! {
        <SettingsRow aria_label=title.clone() test_id=format!("terminal-setup-{id}") on_click=click>
            <IconTile size=IconTileSize::Compact>
                <LucideIcon icon color size=18 />
            </IconTile>
            <ListItemText>
                <span>{title}</span>
                {default
                    .then(|| {
                        view! { <span>{t_string!(i18n, terminal_layouts.default_badge)}</span> }
                    })}
            </ListItemText>
            <Chevron />
        </SettingsRow>
    }
}
