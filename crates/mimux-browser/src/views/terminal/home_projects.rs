//! Home's project activity, feeds, and review actions.

use std::collections::HashSet;

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{
    agents::{AGENT_THREAD_SEARCH_CHARS_MAX, AgentElapsed, AgentTime},
    apps::{AppId, AppLink, items::AppItemId},
    details::DetailsUrgency,
};

use super::{
    available_terminal_sessions::AvailableTerminalSessionsContext,
    home_add_project::HomeAddProject,
    home_membership::HomeMembership,
    profile_terminal_tabs::ProfileTerminalTabsContext,
    terminal_model::terminal_tabs::{TerminalRailSources, VisibleTerminalTab, terminal_rail},
    terminal_state::TerminalSessionsContext,
    ui::terminal_status::TerminalSessionStatusGlyph,
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::ui::{
        button::{Button, ButtonSize, ButtonVariant},
        icon_tile::{IconTile, IconTileSize, IconTileTone},
        lucide_icon::LucideIcon,
        status_state::{StatusState, StatusStateVariant},
        text_input::{TextInput, TextInputType},
    },
    views::{
        agents::{
            agent_list::{ReconnectingHosts, use_agent_clock, use_answer_agent},
            agent_resume_dialog::AgentResumeDialog,
            agent_row::AgentRowActions,
            agent_thread_row::{AgentThreadRow, ThreadReviewActions},
            agent_threads::{ListedThread, ThreadZone},
            agents_feed::{AgentsContext, AgentsFeed},
            closed_thread_search::{
                ClosedSearchResults, ClosedThreadSearch, use_closed_thread_search,
            },
            thread_review::use_threads,
        },
        apps::api::list_apps::use_listed_apps,
        details::{
            app_item_row::AppItemRow,
            app_items_feed::{AppItemsContext, AppItemsFeed},
            details_app_buttons::{DetailsApp, DetailsAppButtons},
            details_groups::{
                DetailsEntryKey, DetailsGroupKey, DetailsProjectGroup, DetailsScreenState,
                DetailsSource, agents_source, apps_source, details_apps, details_groups,
            },
            details_labels::item_since_text,
            details_lifecycle::{ClosedThreadList, DetailsZone},
            details_project::DetailsProject,
        },
        projects::{api::query::use_list_projects, project_appearance::ProjectAppearanceMark},
    },
};

/// What each project's block reads and asks of the screen.
#[derive(Clone, Copy)]
struct DetailsBlocks {
    groups: Memo<Vec<DetailsProjectGroup>>,
    keys: Memo<Vec<DetailsGroupKey>>,
    agents: AgentRowActions,
    threads: Memo<Vec<ListedThread>>,
    review: ThreadReviewActions,
    resume: Callback<ListedThread>,
    apps: ReadSignal<AppItemsFeed>,
}

#[derive(Clone, Copy)]
struct HomeProjects {
    blocks: DetailsBlocks,
    screen_state: Memo<DetailsScreenState>,
    header_apps: Memo<Vec<DetailsApp>>,
    agents_feed: ReadSignal<AgentsFeed>,
    resume_thread: RwSignal<Option<ListedThread>>,
    resume_open: RwSignal<bool>,
}

pub(super) fn provide_home_projects() -> Signal<AgentTime> {
    let agents = expect_context::<AgentsContext>();
    agents.show_details();
    let app_items = expect_context::<AppItemsContext>();
    app_items.show_details();
    let agents_feed = agents.feed();
    let apps_feed = app_items.feed();
    let now = use_agent_clock();
    let (threads, review) = use_threads(agents_feed, now);
    let (groups, screen_state) = use_details_groups(agents_feed, apps_feed, threads);
    let header_apps = use_header_apps(apps_feed);
    let resume_thread = RwSignal::new(None);
    let resume_open = RwSignal::new(false);
    let on_resume = Callback::new(move |thread| {
        resume_thread.set(Some(thread));
        resume_open.set(true);
    });
    let blocks = use_details_blocks(groups, threads, apps_feed, now, review, on_resume);
    provide_context(HomeProjects {
        blocks,
        screen_state,
        header_apps,
        agents_feed,
        resume_thread,
        resume_open,
    });
    now
}

#[component]
pub(super) fn HomeApps() -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let apps = expect_context::<HomeProjects>().header_apps;
    view! {
        <Show when=move || apps.with(|apps| !apps.is_empty())>
            <div class="home-apps">
                <span>{t_string!(i18n, details.apps)}</span>
                <DetailsAppButtons
                    apps
                    on_open=Callback::new(move |app: AppId| {
                        navigation.apps.screen(app, AppLink::default());
                    })
                />
            </div>
        </Show>
    }
}

#[component]
pub(super) fn HomeProjectList() -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let home = expect_context::<HomeProjects>();
    let blocks = home.blocks;
    let tabs = use_home_project_tabs(blocks.groups);
    view! {
        <Show when=move || home.screen_state.get() == DetailsScreenState::Unavailable>
            <StatusState
                message=t_string!(i18n, details.unavailable)
                variant=StatusStateVariant::Error
            />
        </Show>
        <div class="details-list">
            <For each=move || blocks.keys.get() key=Clone::clone let:key>
                <DetailsGroupBlock key blocks tabs />
            </For>
        </div>
        <HomeAddProject />
        <ClosedThreads blocks feed=home.agents_feed />
        <ReconnectingHosts feed=home.agents_feed />
        <AgentResumeDialog
            selected=home.resume_thread
            open=home.resume_open
            on_open=Callback::new(move |session| navigation.terminal.terminal(session))
            on_created=Callback::new(move |session| navigation.terminal.created(session))
        />
    }
}

fn use_home_project_tabs(groups: Memo<Vec<DetailsProjectGroup>>) -> Memo<Vec<VisibleTerminalTab>> {
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let profile_tabs = expect_context::<ProfileTerminalTabsContext>();
    let open_names = expect_context::<TerminalSessionsContext>().open_names();
    let gateway = expect_context::<crate::views::connections::gateway::Gateway>();
    Memo::new(move |_| {
        let projects = groups.with(|groups| {
            groups
                .iter()
                .filter_map(|group| group.project.clone())
                .collect::<Vec<_>>()
        });
        let order = projects
            .iter()
            .map(|project| mimux_models::ProfileProject::new(project.id().clone()))
            .collect::<Vec<_>>();
        open_names
            .with(|open| {
                terminal_rail(&TerminalRailSources {
                    profile_projects: Some(&order),
                    profile_tabs: profile_tabs.tabs().as_ref(),
                    project_selections: Some(&profile_tabs.project_selections()),
                    projects: &projects,
                    available_terminal_sessions: &available.session_names_or_empty(),
                    open,
                    gateway: &gateway.machine(),
                    away: &available.away_hosts(),
                })
            })
            .tabs
            .into_iter()
            .filter(|tab| tab.project_id.is_some())
            .collect()
    })
}

/// The active profile's project activity, as [`details_groups`] orders it.
fn use_details_groups(
    agents_feed: ReadSignal<AgentsFeed>,
    apps_feed: ReadSignal<AppItemsFeed>,
    threads: Memo<Vec<ListedThread>>,
) -> (Memo<Vec<DetailsProjectGroup>>, Memo<DetailsScreenState>) {
    let members = expect_context::<HomeMembership>().members();
    let projects = use_list_projects();
    let home = Memo::new(move |_| {
        let members = members.get()?;
        projects.with(|projects| {
            let catalog = projects.as_ref()?.as_ref().ok()?;
            Some((catalog.clone(), members))
        })
    });
    let groups = Memo::new(move |_| {
        let home = home.read();
        let apps = apps_feed.read();
        let apps = match apps_source(&apps) {
            DetailsSource::Known(feeds) => feeds,
            DetailsSource::Loading | DetailsSource::Unavailable => &[],
        };
        home.as_ref().map_or_else(Vec::new, |(catalog, members)| {
            details_groups(catalog, members, &threads.read(), apps)
        })
    });
    let screen_state = Memo::new(move |_| {
        if home.with(Option::is_none) {
            return DetailsScreenState::Empty;
        }
        let agents = agents_feed.read();
        let apps = apps_feed.read();
        if threads.with(|threads| {
            threads
                .iter()
                .any(|thread| matches!(thread.zone(), ThreadZone::Closed { .. }))
        }) {
            DetailsScreenState::Listed
        } else {
            DetailsScreenState::new(&agents_source(&agents), &apps_source(&apps), &groups.read())
        }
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

/// The actions shared by the project activity rows.
fn use_details_blocks(
    groups: Memo<Vec<DetailsProjectGroup>>,
    threads: Memo<Vec<ListedThread>>,
    apps_feed: ReadSignal<AppItemsFeed>,
    now: Signal<AgentTime>,
    review: ThreadReviewActions,
    resume: Callback<ListedThread>,
) -> DetailsBlocks {
    let navigation = use_app_navigation();
    let keys = Memo::new(move |_| {
        groups
            .read()
            .iter()
            .map(DetailsProjectGroup::key)
            .collect::<Vec<_>>()
    });
    let answering = RwSignal::new(HashSet::new());
    let agents_feed = expect_context::<AgentsContext>();
    DetailsBlocks {
        groups,
        keys,
        agents: AgentRowActions {
            now,
            answering: answering.into(),
            // The feed names its own box's agents with no host; their sessions open on that box.
            open: Callback::new(move |session| {
                navigation
                    .terminal
                    .terminal(agents_feed.gateway_untracked().absolute_session(session));
            }),
            answer: use_answer_agent(answering),
        },
        threads,
        review,
        resume,
        apps: apps_feed,
    }
}

#[component]
fn DetailsGroupBlock(
    key: DetailsGroupKey,
    blocks: DetailsBlocks,
    tabs: Memo<Vec<VisibleTerminalTab>>,
) -> impl IntoView {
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
            group
                .as_ref()
                .map_or_else(Vec::new, |group| group.entries.clone())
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
                    .map_or_default(|project| project.appearance().clone())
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
    let navigation = use_app_navigation();
    let tab_key = key.clone();
    let tab = Memo::new(move |_| {
        tabs.with(|tabs| tabs.iter().find(|tab| tab.project_id == tab_key).cloned())
    });
    let on_open = key.as_ref().map(|_| {
        Callback::new(move |()| {
            if let Some(tab) = tab.get_untracked() {
                navigation.terminal.terminal(tab.activation_name);
            }
        })
    });
    let membership = expect_context::<HomeMembership>();
    let on_remove =
        key.map(|id| Callback::new(move |()| membership.remove(&id, name.get_untracked())));
    let session_name = project
        .get_untracked()
        .map(|project| project.mux_session_name().to_string());
    let status = ViewFn::from(move || {
        move || {
            tab.get().map(|tab| view! { <TerminalSessionStatusGlyph names=tab.session_names selected=tab.activation_name /> })
        }
    });
    view! {
        <DetailsProject
            mark
            name
            summary
            needs_you=Signal::derive(move || {
                group.with(|group| group.as_ref().map_or(0, DetailsProjectGroup::needs_you))
            })
            has_entries=Signal::derive(move || entries.with(|entries| !entries.is_empty()))
            on_open
            on_remove
            pending=Signal::derive(move || membership.pending())
            session_name
            status
        >
            {[
                DetailsUrgency::NeedsYou,
                DetailsUrgency::ToReview,
                DetailsUrgency::Working,
                DetailsUrgency::Settled,
            ]
                .into_iter()
                .map(|urgency| {
                    let keys = Memo::new(move |_| {
                        entries
                            .with(|entries| {
                                entries
                                    .iter()
                                    .filter(|entry| entry.urgency() == urgency)
                                    .map(|entry| entry.key.clone())
                                    .collect::<Vec<_>>()
                            })
                    });
                    view! {
                        <DetailsZone urgency count=Signal::derive(move || keys.with(Vec::len))>
                            <For each=move || keys.get() key=Clone::clone let:entry>
                                {match entry {
                                    DetailsEntryKey::Agent(key) => {
                                        view! { <ThreadListRow key blocks /> }.into_any()
                                    }
                                    DetailsEntryKey::Item { app, item } => {
                                        view! { <AppItemListRow app item blocks /> }.into_any()
                                    }
                                }}
                            </For>
                        </DetailsZone>
                    }
                })
                .collect_view()}
        </DetailsProject>
    }
}

#[component]
fn ThreadListRow(
    key: mimux_models::agents::AgentKey,
    blocks: DetailsBlocks,
    #[prop(optional)] closed: bool,
) -> impl IntoView {
    let i18n = use_i18n();
    let projects = use_list_projects();
    let thread = Memo::new(move |_| {
        blocks
            .threads
            .with(|threads| threads.iter().find(|thread| thread.key() == key).cloned())
    });
    move || {
        let thread = thread.get()?;
        let project_label = closed.then(|| {
            closed_project_name(projects, &thread)
                .unwrap_or_else(|| t_string!(i18n, details.other).to_owned())
        });
        Some(view! {
            <AgentThreadRow
                thread
                rows=blocks.agents
                review=blocks.review
                on_resume=blocks.resume
                project_label
            />
        })
    }
}

/// The name of the project whose session grammar owns a closed thread's session.
fn closed_project_name(
    projects: crate::views::projects::api::query::ProjectCatalog,
    thread: &ListedThread,
) -> Option<String> {
    projects.with(|projects| {
        projects
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .and_then(|projects| {
                crate::views::terminal::terminal_model::project_sessions::project_for_session(
                    projects,
                    &thread.agent().hosted().session(),
                )
            })
            .map(|project| project.display_name().to_string())
    })
}

#[component]
fn ClosedThreads(blocks: DetailsBlocks, feed: ReadSignal<AgentsFeed>) -> impl IntoView {
    let search = use_closed_thread_search();
    let keys = Memo::new(move |_| {
        blocks.threads.with(|threads| {
            threads
                .iter()
                .filter(|thread| matches!(thread.zone(), ThreadZone::Closed { .. }))
                .map(ListedThread::key)
                .collect::<Vec<_>>()
        })
    });
    let searching = Memo::new(move |_| {
        search
            .results
            .with(|results| *results != ClosedSearchResults::Idle)
    });
    // What the search found, except threads reopened since, which their zone now shows.
    let found = Memo::new(move |_| {
        search.results.with(|results| {
            let ClosedSearchResults::Found { listings, .. } = results else {
                return Vec::new();
            };
            feed.with(|feed| {
                let history = match feed {
                    AgentsFeed::Known { history, .. } => history.as_ref(),
                    _ => None,
                };
                blocks.threads.with(|threads| {
                    listings
                        .iter()
                        .filter_map(|listing| ListedThread::found_closed(listing, history))
                        .filter(|found| {
                            !threads.iter().any(|thread| {
                                thread.key() == found.key()
                                    && !matches!(thread.zone(), ThreadZone::Closed { .. })
                            })
                        })
                        .collect::<Vec<_>>()
                })
            })
        })
    });
    view! {
        <ClosedThreadList
            count=Signal::derive(move || {
                if searching.get() { found.with(Vec::len) } else { keys.with(Vec::len) }
            })
            searching=searching.into()
            search=ViewFn::from(move || view! { <ClosedSearchField search /> })
        >
            <Show
                when=move || !searching.get()
                fallback=move || view! { <FoundClosedThreads search found blocks /> }
            >
                <For each=move || keys.get() key=Clone::clone let:key>
                    <ThreadListRow key blocks closed=true />
                </For>
            </Show>
        </ClosedThreadList>
    }
}

#[component]
fn ClosedSearchField(search: ClosedThreadSearch) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div class="details-closed-search">
            <TextInput
                value=search.query
                on_input=Callback::new(move |value| search.query.set(value))
                placeholder=t_string!(i18n, details.closed_search).to_owned()
                aria_label=t_string!(i18n, details.closed_search).to_owned()
                input_type=TextInputType::Search
                max_length=AGENT_THREAD_SEARCH_CHARS_MAX
                test_id="details-closed-search"
                leading=Box::new(|| {
                    view! { <LucideIcon icon=icondata::LuSearch size=18 /> }.into_any()
                })
            />
        </div>
    }
}

/// The closed threads the search found, and what the search says beside them.
#[component]
fn FoundClosedThreads(
    search: ClosedThreadSearch,
    found: Memo<Vec<ListedThread>>,
    blocks: DetailsBlocks,
) -> impl IntoView {
    let i18n = use_i18n();
    let projects = use_list_projects();
    let status = move || {
        search.results.with(|results| match results {
            ClosedSearchResults::Searching => {
                Some(t_string!(i18n, details.closed_search_running).to_owned())
            }
            ClosedSearchResults::Found { .. } if found.with(Vec::is_empty) => {
                Some(t_string!(i18n, details.closed_search_none).to_owned())
            }
            ClosedSearchResults::Idle | ClosedSearchResults::Found { .. } => None,
            ClosedSearchResults::Failed(message) => Some(message.clone()),
        })
    };
    let more = Signal::derive(move || {
        search.results.with(|results| match results {
            ClosedSearchResults::Found {
                next_page_token: Some(_),
                loading_more,
                ..
            } => Some(*loading_more),
            _ => None,
        })
    });
    view! {
        {move || {
            status()
                .map(|status| {
                    view! {
                        <p class="details-closed-note" role="status">
                            {status}
                        </p>
                    }
                })
        }}
        <For each=move || found.get() key=ListedThread::key let:thread>
            {
                let project_label = Some(
                    closed_project_name(projects, &thread)
                        .unwrap_or_else(|| t_string!(i18n, details.other).to_owned()),
                );
                view! {
                    <AgentThreadRow
                        thread
                        rows=blocks.agents
                        review=blocks.review
                        on_resume=blocks.resume
                        project_label
                    />
                }
            }
        </For>
        {move || {
            more.get()
                .map(|loading| {
                    view! {
                        <div class="details-closed-more">
                            <Button
                                variant=ButtonVariant::Ghost
                                size=ButtonSize::Compact
                                loading=loading
                                on_click=search.more
                            >
                                {t_string!(i18n, details.closed_search_more)}
                            </Button>
                        </div>
                    }
                })
        }}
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
