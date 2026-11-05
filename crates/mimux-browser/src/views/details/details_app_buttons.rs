//! The apps' buttons in the Details screen's header, after the MUX-0337 "A button in the header"
//! pick: each app's mark with a yellow count of its items that need the user, opening the app's
//! full list on its own screen. Beyond two apps they fold into one Apps menu.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::apps::{AppId, AppName, items::AppIcon};

use crate::{
    shared::ui::{
        disclosure::{Disclosure, use_disclosure_with_initial},
        guided_tour::GuidedTourAnchor,
        header_icon_button::HeaderIconButton,
        icon_dropdown::{IconDropdown, IconDropdownPresentation},
        list_row::{ListRow, ListRowPresentation},
        lucide_icon::LucideIcon,
    },
    views::apps::app_mark::AppMark,
};

pub(crate) const APPS_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("details-apps");

/// How many apps get a button of their own before they fold into the Apps menu.
const APP_BUTTONS_MAX: usize = 2;

/// A configured app as the header shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DetailsApp {
    pub(crate) id: AppId,
    pub(crate) name: AppName,
    pub(crate) icon: Option<AppIcon>,
    /// Its items that need the user, in every project and Other.
    pub(crate) needs_you: usize,
}

#[component]
pub(crate) fn DetailsAppButtons(
    #[prop(into)] apps: Signal<Vec<DetailsApp>>,
    on_open: Callback<AppId>,
) -> impl IntoView {
    // The menu keeps its own open state, so only crossing the bound rebuilds it.
    let folded = Memo::new(move |_| apps.with(|apps| apps.len() > APP_BUTTONS_MAX));
    move || {
        if folded.get() {
            view! { <DetailsAppsMenu apps on_open /> }.into_any()
        } else {
            (move || {
                apps.get()
                    .into_iter()
                    .map(|app| view! { <DetailsAppButton app on_open /> })
                    .collect_view()
            })
            .into_any()
        }
    }
}

#[component]
fn DetailsAppButton(app: DetailsApp, on_open: Callback<AppId>) -> impl IntoView {
    let i18n = use_i18n();
    let label = open_label(i18n.get_locale_untracked(), &app);
    let id = app.id;
    view! {
        <span class="details-app-button" data-tour=APPS_ANCHOR.value()>
            <HeaderIconButton
                aria_label=label
                on_click=Callback::new(move |()| on_open.run(id.clone()))
            >
                <span class="details-app-badge-anchor" aria-hidden="true">
                    <AppMark icon=Signal::stored(app.icon) size=22 />
                    <NeedsYouCount count=app.needs_you />
                </span>
            </HeaderIconButton>
        </span>
    }
}

#[component]
fn DetailsAppsMenu(apps: Signal<Vec<DetailsApp>>, on_open: Callback<AppId>) -> impl IntoView {
    let i18n = use_i18n();
    let disclosure = use_disclosure_with_initial(false);
    let needs_you =
        Memo::new(move |_| apps.with(|apps| apps.iter().map(|app| app.needs_you).sum::<usize>()));
    view! {
        <span class="details-app-button" data-tour=APPS_ANCHOR.value()>
            <IconDropdown
                icon=icondata::LuLayoutGrid
                trigger_icon=ViewFn::from(move || {
                    view! {
                        <span class="details-app-badge-anchor">
                            <LucideIcon icon=icondata::LuLayoutGrid size=20 />
                            <NeedsYouCount count=needs_you />
                        </span>
                    }
                })
                presentation=IconDropdownPresentation::Menu
                aria_label=Signal::derive(move || t_string!(i18n, details.apps).to_owned())
                disclosure
            >
                <div class="details-apps-menu">
                    {move || {
                        apps.get()
                            .into_iter()
                            .map(|app| view! { <DetailsAppsMenuRow app disclosure on_open /> })
                            .collect_view()
                    }}
                </div>
            </IconDropdown>
        </span>
    }
}

#[component]
fn DetailsAppsMenuRow(
    app: DetailsApp,
    disclosure: Disclosure,
    on_open: Callback<AppId>,
) -> impl IntoView {
    let i18n = use_i18n();
    let label = open_label(i18n.get_locale_untracked(), &app);
    let id = app.id;
    view! {
        <ListRow
            presentation=ListRowPresentation::CompactMenu
            aria_label=label
            on_click=Callback::new(move |()| {
                disclosure.close();
                on_open.run(id.clone());
            })
        >
            <AppMark icon=Signal::stored(app.icon) size=20 />
            <span class="details-apps-menu-name">{app.name.to_string()}</span>
            <NeedsYouCount count=app.needs_you />
        </ListRow>
    }
}

#[component]
fn NeedsYouCount(#[prop(into)] count: Signal<usize>) -> impl IntoView {
    move || {
        let count = count.get();
        (count > 0).then(|| view! { <span class="details-app-count">{count}</span> })
    }
}

/// Such as "Open Heron, 3 need you".
fn open_label(locale: Locale, app: &DetailsApp) -> String {
    let name = app.name.to_string();
    if app.needs_you > 0 {
        td_string!(
            locale,
            details.open_app_needs_you,
            name = name,
            count = app.needs_you
        )
    } else {
        td_string!(locale, details.open_app, name = name)
    }
}
