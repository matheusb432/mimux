//! The Details screen, after the MUX-0337 picks: a row per project, most urgent first, holding its
//! agents and apps' items; the most urgent opens on arrival, and opening another folds it. Other
//! comes last, then hosts that are reconnecting and Claude and Codex usage at the foot. The header
//! offers each app's full list.

use std::collections::HashSet;

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{
    agents::{AgentElapsed, AgentTaskId, AgentTime},
    apps::{AppId, AppLink, items::AppItemId},
};

use super::{
    app_item_row::AppItemRow,
    app_items_feed::{AppItemsContext, AppItemsFeed},
    details_app_buttons::{DetailsApp, DetailsAppButtons},
    details_groups::{
        DetailsEntryKey, DetailsGroupKey, DetailsProjectGroup, DetailsScreenState, DetailsSource,
        agents_source, apps_source, details_apps, details_groups, home_projects,
    },
    details_labels::item_since_text,
    details_project::DetailsProject,
    details_tour::DETAILS_TOUR,
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        expansion::Expansion,
        ui::{
            app_bar::AppBar,
            icon_tile::{IconTile, IconTileSize, IconTileTone},
            lucide_icon::LucideIcon,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::{
        agents::{
            agent_list::{AgentListRow, ReconnectingHosts, use_agent_clock, use_answer_agent},
            agent_row::AgentRowActions,
            agent_task_dialog::AgentTaskDialog,
            agents_feed::{AgentsContext, AgentsFeed},
            usage_strip::UsageStrip,
        },
        apps::api::list_apps::use_listed_apps,
        profiles::api::query::use_get_active_profile,
        projects::{api::query::use_list_projects, project_appearance::ProjectAppearanceMark},
    },
};

/// What each project's block reads and asks of the screen.
#[derive(Clone, Copy)]
struct DetailsBlocks {
    groups: Memo<Vec<DetailsProjectGroup>>,
    keys: Memo<Vec<DetailsGroupKey>>,
    open: Memo<Option<DetailsGroupKey>>,
    toggle: Callback<DetailsGroupKey>,
    agents: AgentRowActions,
    agents_feed: ReadSignal<AgentsFeed>,
    apps: ReadSignal<AppItemsFeed>,
}

#[component]
pub(crate) fn DetailsView() -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let agents = expect_context::<AgentsContext>();
    agents.show_details();
    let app_items = expect_context::<AppItemsContext>();
    app_items.show_details();
    let agents_feed = agents.feed();
    let apps_feed = app_items.feed();
    let (groups, screen_state) = use_details_groups(agents_feed, apps_feed);
    let header_apps = use_header_apps(apps_feed);
    let task = RwSignal::new(None);
    let task_open = RwSignal::new(false);
    let now = use_agent_clock();
    let blocks = use_details_blocks(groups, agents_feed, apps_feed, now, {
        Callback::new(move |id| {
            task.set(Some(id));
            task_open.set(true);
        })
    });
    let group_keys = blocks.keys;
    view! {
        <Screen>
            <AppBar
                title=t_string!(i18n, details.title)
                on_back=Callback::new(move |()| navigation.terminal.picker())
                guide=DETAILS_TOUR
            >
                <div class="details-header-actions">
                    <DetailsAppButtons
                        apps=header_apps
                        on_open=Callback::new(move |app: AppId| {
                            navigation.apps.screen(app, AppLink::default());
                        })
                    />
                </div>
            </AppBar>
            <ScreenBody presentation=ScreenBodyPresentation::Picker>
                <Show when=move || screen_state.get() == DetailsScreenState::Loading>
                    <StatusState
                        message=t_string!(i18n, details.loading)
                        variant=StatusStateVariant::Loading
                    />
                </Show>
                <Show when=move || screen_state.get() == DetailsScreenState::Unavailable>
                    <StatusState
                        message=t_string!(i18n, details.unavailable)
                        variant=StatusStateVariant::Error
                    />
                </Show>
                <Show when=move || screen_state.get() == DetailsScreenState::Empty>
                    <StatusState message=t_string!(i18n, details.none) />
                </Show>
                <Show when=move || screen_state.get() == DetailsScreenState::Listed>
                    <div class="details-list">
                        <For each=move || group_keys.get() key=Clone::clone let:key>
                            <DetailsGroupBlock key blocks />
                        </For>
                    </div>
                </Show>
                <ReconnectingHosts feed=agents_feed />
            </ScreenBody>
            <UsageStrip now />
            <AgentTaskDialog task open=task_open />
        </Screen>
    }
}

/// The groups the feeds and the catalog make, in Details order, and what the screen shows.
fn use_details_groups(
    agents_feed: ReadSignal<AgentsFeed>,
    apps_feed: ReadSignal<AppItemsFeed>,
) -> (Memo<Vec<DetailsProjectGroup>>, Memo<DetailsScreenState>) {
    let profile = use_get_active_profile();
    let projects = use_list_projects();
    let home = Memo::new(move |_| {
        let profile = profile.get().and_then(Result::ok).flatten();
        projects.with(|projects| {
            projects
                .as_ref()
                .and_then(|projects| projects.as_ref().ok())
                .map(|catalog| home_projects(catalog, profile.as_ref()))
        })
    });
    let groups = Memo::new(move |_| {
        let home = home.read();
        let agents = agents_feed.read();
        let apps = apps_feed.read();
        let agents = match agents_source(&agents) {
            DetailsSource::Known(snapshot) => Some(snapshot),
            DetailsSource::Loading | DetailsSource::Unavailable => None,
        };
        let apps = match apps_source(&apps) {
            DetailsSource::Known(feeds) => feeds,
            DetailsSource::Loading | DetailsSource::Unavailable => &[],
        };
        details_groups(home.as_deref().unwrap_or_default(), agents, apps)
    });
    let screen_state = Memo::new(move |_| {
        // The catalog decides where agents and items go, so they wait for it.
        if projects.with(Option::is_none) {
            return DetailsScreenState::Loading;
        }
        let agents = agents_feed.read();
        let apps = apps_feed.read();
        DetailsScreenState::new(&agents_source(&agents), &apps_source(&apps), &groups.read())
    });
    (groups, screen_state)
}

fn use_header_apps(apps_feed: ReadSignal<AppItemsFeed>) -> Memo<Vec<DetailsApp>> {
    let listed_apps = use_listed_apps();
    Memo::new(move |_| {
        let listed = listed_apps.read();
        match &*apps_feed.read() {
            AppItemsFeed::Known(feeds) => details_apps(&listed, feeds),
            AppItemsFeed::Loading | AppItemsFeed::Summarized(_) | AppItemsFeed::Unavailable => {
                details_apps(&listed, &[])
            }
        }
    })
}

/// Which project shows open and what its agents' rows do.
fn use_details_blocks(
    groups: Memo<Vec<DetailsProjectGroup>>,
    agents_feed: ReadSignal<AgentsFeed>,
    apps_feed: ReadSignal<AppItemsFeed>,
    now: ReadSignal<AgentTime>,
    show_task: Callback<AgentTaskId>,
) -> DetailsBlocks {
    let navigation = use_app_navigation();
    let keys = Memo::new(move |_| {
        groups
            .read()
            .iter()
            .map(DetailsProjectGroup::key)
            .collect::<Vec<_>>()
    });
    let project_expansion = RwSignal::new(Expansion::<DetailsGroupKey>::First);
    let open = Memo::new(move |_| project_expansion.read().expanded(&keys.read()).cloned());
    let answering = RwSignal::new(HashSet::new());
    DetailsBlocks {
        groups,
        keys,
        open,
        toggle: Callback::new(move |key: DetailsGroupKey| {
            let next = project_expansion
                .read_untracked()
                .select(&key, &keys.read_untracked());
            project_expansion.set(next);
        }),
        agents: AgentRowActions {
            now,
            answering: answering.into(),
            open: Callback::new(move |session| navigation.terminal.terminal(session)),
            show_task,
            answer: use_answer_agent(answering),
        },
        agents_feed,
        apps: apps_feed,
    }
}

#[component]
fn DetailsGroupBlock(key: DetailsGroupKey, blocks: DetailsBlocks) -> impl IntoView {
    let i18n = use_i18n();
    let group = Memo::new({
        let key = key.clone();
        move |_| {
            blocks
                .groups
                .with(|groups| groups.iter().find(|group| group.key() == key).cloned())
        }
    });
    let summary = Signal::derive(move || {
        let locale = i18n.get_locale();
        group.with(|group| {
            group.as_ref().map_or_else(Vec::new, |group| {
                blocks.apps.with(|feed| {
                    group.summary(locale, |app| match feed {
                        AppItemsFeed::Known(feeds) => feeds
                            .iter()
                            .find(|feed| &feed.app == app)
                            .and_then(|feed| feed.items.count_label().cloned()),
                        AppItemsFeed::Loading
                        | AppItemsFeed::Summarized(_)
                        | AppItemsFeed::Unavailable => None,
                    })
                })
            })
        })
    });
    let entries = Memo::new(move |_| {
        group.with(|group| {
            group.as_ref().map_or_else(Vec::new, |group| {
                group
                    .entries
                    .iter()
                    .map(|entry| entry.key.clone())
                    .collect::<Vec<_>>()
            })
        })
    });
    let project = Memo::new(move |_| {
        group.with(|group| group.as_ref().and_then(|group| group.project.clone()))
    });
    let name = Signal::derive(move || {
        project.with(|project| {
            project.as_ref().map_or_else(
                || t_string!(i18n, details.other).to_owned(),
                |project| project.display_name().to_string(),
            )
        })
    });
    let mark = if key.is_some() {
        let appearance = Signal::derive(move || {
            project.with(|project| {
                project
                    .as_ref()
                    .map(|project| project.appearance().clone())
                    .unwrap_or_default()
            })
        });
        ViewFn::from(move || view! { <ProjectAppearanceMark appearance size=20 /> })
    } else {
        ViewFn::from(|| {
            view! {
                <IconTile size=IconTileSize::Standard tone=IconTileTone::Neutral>
                    <LucideIcon icon=icondata::LuInbox size=20 />
                </IconTile>
            }
        })
    };
    let toggle_key = key.clone();
    view! {
        <DetailsProject
            mark
            name
            summary
            needs_you=Signal::derive(move || {
                group.with(|group| group.as_ref().map_or(0, DetailsProjectGroup::needs_you))
            })
            open=Signal::derive(move || blocks.open.with(|open| open.as_ref() == Some(&key)))
            on_toggle=Callback::new(move |()| blocks.toggle.run(toggle_key.clone()))
        >
            <For each=move || entries.get() key=Clone::clone let:entry>
                {match entry {
                    DetailsEntryKey::Agent(key) => {
                        view! { <AgentListRow key feed=blocks.agents_feed rows=blocks.agents /> }
                            .into_any()
                    }
                    DetailsEntryKey::Item { app, item } => {
                        view! { <AppItemListRow app item blocks /> }.into_any()
                    }
                }}
            </For>
        </DetailsProject>
    }
}

/// The row of an app's item, following it through the feed, which opens where the item lives.
#[component]
fn AppItemListRow(app: AppId, item: AppItemId, blocks: DetailsBlocks) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let found = Memo::new({
        let app = app.clone();
        move |_| {
            blocks.apps.with(|feed| match feed {
                AppItemsFeed::Known(feeds) => {
                    let feed = feeds.iter().find(|feed| feed.app == app)?;
                    let found = feed.items.as_slice().iter().find(|held| held.id == item)?;
                    Some((found.clone(), feed.icon.clone()))
                }
                AppItemsFeed::Loading | AppItemsFeed::Summarized(_) | AppItemsFeed::Unavailable => {
                    None
                }
            })
        }
    });
    move || {
        let (item, icon) = found.get()?;
        let state = item.state;
        let since = item.since;
        let app = app.clone();
        let project = item.project.clone();
        let link = item.link.clone();
        Some(view! {
            <AppItemRow
                icon=Signal::stored(icon)
                title=item.title.as_ref().to_owned()
                detail=item.detail.as_ref().to_owned()
                state
                since=Signal::derive(move || {
                    since
                        .map(|since| {
                            item_since_text(
                                i18n.get_locale(),
                                state,
                                AgentElapsed::between(since, blocks.agents.now.get()),
                            )
                        })
                })
                on_open=Callback::new(move |()| {
                    navigation.apps.item(project.clone(), app.clone(), link.clone());
                })
            />
        })
    }
}
