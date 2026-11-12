//! Home project grouping, activity ordering, summaries, and app shortcuts.

use std::collections::HashMap;

use leptos_i18n::td_string;
use mimux_i18n::Locale;
use mimux_models::{
    ProfileProject, Project, ProjectId, SessionName,
    agents::{AgentActivity, AgentKey, AgentPending, AgentsSnapshot},
    apps::{
        AppId,
        items::{AppFeed, AppItemCountLabel, AppItemId},
    },
    details::{DetailsGroup, DetailsRank, DetailsUrgency},
};

use super::{
    app_items_feed::AppItemsFeed,
    details_app_buttons::DetailsApp,
    details_labels::{agents_text, items_text, need_you_text},
    details_project::{DetailsSummarySegment, DetailsSummaryTone},
};
use crate::views::{
    agents::{
        agent_threads::{ListedThread, ThreadZone},
        agents_feed::AgentsFeed,
    },
    apps::api::list_apps::ListedApp,
    terminal::terminal_model::project_sessions::project_for_session,
};

/// What one source of Details, the agents or the apps' items, holds now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DetailsSource<T> {
    Loading,
    /// It reports nothing here: the server offers none, or no app is configured.
    Unavailable,
    Known(T),
}

impl<T> DetailsSource<T> {
    const fn is_known(&self) -> bool {
        matches!(self, Self::Known(_))
    }

    const fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }
}

/// The agents in detail; their summary alone counts as loading.
pub(crate) const fn agents_source(feed: &AgentsFeed) -> DetailsSource<&AgentsSnapshot> {
    match feed {
        AgentsFeed::Known { snapshot, .. } => DetailsSource::Known(snapshot),
        AgentsFeed::Loading | AgentsFeed::Summarized(_) => DetailsSource::Loading,
        AgentsFeed::Unavailable => DetailsSource::Unavailable,
    }
}

/// The apps' items in detail; their counts alone count as loading, and no apps as unavailable.
pub(crate) fn apps_source(feed: &AppItemsFeed) -> DetailsSource<&[AppFeed]> {
    match feed {
        AppItemsFeed::Known(feeds) if feeds.is_empty() => DetailsSource::Unavailable,
        AppItemsFeed::Known(feeds) => DetailsSource::Known(feeds),
        AppItemsFeed::Loading | AppItemsFeed::Summarized(_) => DetailsSource::Loading,
        AppItemsFeed::Unavailable => DetailsSource::Unavailable,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DetailsScreenState {
    Loading,
    Unavailable,
    Empty,
    Listed,
}

impl DetailsScreenState {
    pub(crate) fn new<A, I>(
        agents: &DetailsSource<A>,
        apps: &DetailsSource<I>,
        groups: &[DetailsProjectGroup],
    ) -> Self {
        if groups.iter().any(|group| !group.entries.is_empty()) {
            Self::Listed
        } else if agents.is_loading() || apps.is_loading() {
            Self::Loading
        } else if agents.is_known() || apps.is_known() {
            Self::Empty
        } else {
            Self::Unavailable
        }
    }
}

/// A group's key: its project, or `None` for Other.
pub(crate) type DetailsGroupKey = Option<ProjectId>;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum DetailsEntryKey {
    Agent(AgentKey),
    Item { app: AppId, item: AppItemId },
}

/// What an agent that needs its owner asks, as its project's heading names it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AgentRequest {
    Permission,
    Question,
    Input,
    Failed,
}

impl AgentRequest {
    const fn new(activity: &AgentActivity) -> Option<Self> {
        match activity {
            AgentActivity::Waiting(AgentPending::Permission(_)) => Some(Self::Permission),
            AgentActivity::Waiting(AgentPending::Questions(_)) => Some(Self::Question),
            AgentActivity::Waiting(AgentPending::Input(_)) => Some(Self::Input),
            AgentActivity::Errored(_) => Some(Self::Failed),
            AgentActivity::Working | AgentActivity::Done(_) => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum DetailsEntryKind {
    Agent {
        session: SessionName,
        request: Option<AgentRequest>,
    },
    Item {
        app: AppId,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DetailsEntry {
    pub(crate) key: DetailsEntryKey,
    pub(crate) kind: DetailsEntryKind,
    rank: DetailsRank,
}

impl DetailsEntry {
    pub(crate) const fn urgency(&self) -> DetailsUrgency {
        self.rank.urgency
    }

    /// Where mimux-gui's Agents sidebar lists the entry: by urgency, with a failed turn after
    /// everything that waits on the user, then by its rank's time.
    fn listing_order(&self) -> (DetailsUrgency, bool, DetailsRank) {
        let failed = matches!(
            self.kind,
            DetailsEntryKind::Agent {
                request: Some(AgentRequest::Failed),
                ..
            }
        );
        (self.rank.urgency, failed, self.rank)
    }

    fn needs_you(&self) -> bool {
        self.rank.urgency == DetailsUrgency::NeedsYou
    }
}

/// A project and its entries, most urgent first; Other's has no project.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DetailsProjectGroup {
    pub(crate) project: Option<Project>,
    pub(crate) entries: Vec<DetailsEntry>,
}

impl DetailsProjectGroup {
    pub(crate) fn key(&self) -> DetailsGroupKey {
        self.project.as_ref().map(|project| project.id().clone())
    }

    /// How many entries need the user.
    pub(crate) fn needs_you(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.needs_you())
            .count()
    }

    /// The heading's line: the most urgent entry named when it is an agent that needs its
    /// owner, then the rest counted in the order their first entry comes, such as "atlas-2 wants
    /// permission · 1 round waiting · 1 working".
    pub(crate) fn summary(
        &self,
        locale: Locale,
        count_label: impl Fn(&AppId) -> Option<AppItemCountLabel>,
    ) -> Vec<DetailsSummarySegment> {
        #[derive(Clone, Copy, Eq, Hash, PartialEq)]
        enum Counted<'a> {
            AgentsNeedingOwner,
            AppWaiting(&'a AppId),
            Working,
            ToReview,
            Done,
        }
        let mut segments = Vec::new();
        let mut entries = self.entries.iter().peekable();
        if let Some(DetailsEntryKind::Agent {
            session,
            request: Some(request),
        }) = entries.peek().map(|entry| &entry.kind)
        {
            segments.push(DetailsSummarySegment {
                text: agent_request_text(locale, session, *request),
                tone: if *request == AgentRequest::Failed {
                    DetailsSummaryTone::Danger
                } else {
                    DetailsSummaryTone::Warning
                },
            });
            entries.next();
        }
        let mut order = Vec::new();
        let mut counts = HashMap::new();
        for entry in entries {
            let counted = match (&entry.kind, entry.rank.urgency) {
                (DetailsEntryKind::Agent { .. }, DetailsUrgency::NeedsYou) => {
                    Counted::AgentsNeedingOwner
                }
                (DetailsEntryKind::Item { app }, DetailsUrgency::NeedsYou) => {
                    Counted::AppWaiting(app)
                }
                (_, DetailsUrgency::Working) => Counted::Working,
                (_, DetailsUrgency::ToReview) => Counted::ToReview,
                (_, DetailsUrgency::Settled) => Counted::Done,
            };
            let count = counts.entry(counted).or_insert(0_usize);
            if *count == 0 {
                order.push(counted);
            }
            *count += 1;
        }
        segments.extend(order.into_iter().filter_map(|counted| {
            let count = counts.get(&counted).copied()?;
            let (text, tone) = match counted {
                Counted::AgentsNeedingOwner => (
                    need_you_text(locale, &[(count, agents_text(locale, count))])?,
                    DetailsSummaryTone::Warning,
                ),
                Counted::AppWaiting(app) => (
                    td_string!(
                        locale,
                        details.waiting,
                        subject = items_text(locale, count, count_label(app).as_ref())
                    ),
                    DetailsSummaryTone::Warning,
                ),
                Counted::Working => (
                    td_string!(locale, agents.summary_working, count = count),
                    DetailsSummaryTone::Plain,
                ),
                Counted::ToReview => (
                    td_string!(locale, agents.summary_to_review, count = count),
                    DetailsSummaryTone::Plain,
                ),
                Counted::Done => (
                    td_string!(locale, agents.summary_done, count = count),
                    DetailsSummaryTone::Plain,
                ),
            };
            Some(DetailsSummarySegment { text, tone })
        }));
        segments
    }
}

fn agent_request_text(locale: Locale, session: &SessionName, request: AgentRequest) -> String {
    let session = session.to_string();
    match request {
        AgentRequest::Permission => td_string!(locale, details.agent_permission, session = session),
        AgentRequest::Question => td_string!(locale, details.agent_question, session = session),
        AgentRequest::Input => td_string!(locale, details.agent_input, session = session),
        AgentRequest::Failed => td_string!(locale, details.agent_failed, session = session),
    }
}

/// The active profile's unpaused projects, in its order.
fn profile_projects<'a>(catalog: &'a [Project], members: &[ProfileProject]) -> Vec<&'a Project> {
    members
        .iter()
        .filter_map(|member| {
            catalog
                .iter()
                .find(|project| project.id() == member.id() && project.is_active())
        })
        .collect()
}

/// Files each agent under the catalog project whose sessions it runs in, and each app's item
/// under the project mimux matched it to, when the active profile lists that project; the rest go
/// under Other. Groups with entries come first, ordered by their first entry as mimux-gui's Agents
/// sidebar would list it, and the profile's idle projects follow in its order.
pub(crate) fn details_groups(
    catalog: &[Project],
    members: &[ProfileProject],
    threads: &[ListedThread],
    apps: &[AppFeed],
) -> Vec<DetailsProjectGroup> {
    let projects = profile_projects(catalog, members);
    let mut groups: Vec<DetailsGroup<&Project, DetailsEntry>> = projects
        .iter()
        .map(|project| DetailsGroup {
            project: Some(*project),
            entries: Vec::new(),
        })
        .chain(std::iter::once(DetailsGroup {
            project: None,
            entries: Vec::new(),
        }))
        .collect();
    let other = groups.len() - 1;
    let index_of = |project: Option<&ProjectId>| {
        project
            .and_then(|project| projects.iter().position(|listed| listed.id() == project))
            .unwrap_or(other)
    };
    for thread in threads {
        let Some(urgency) = thread.zone().urgency() else {
            continue;
        };
        let agent = thread.agent().hosted();
        let project = project_for_session(catalog, &agent.session()).map(Project::id);
        groups[index_of(project)].entries.push(DetailsEntry {
            key: DetailsEntryKey::Agent(agent.key()),
            kind: DetailsEntryKind::Agent {
                session: agent.status.session.clone(),
                request: (thread.zone() == ThreadZone::NeedsOwner)
                    .then(|| AgentRequest::new(&agent.status.activity))
                    .flatten(),
            },
            rank: DetailsRank {
                urgency,
                since: Some(thread.since()),
            },
        });
    }
    for feed in apps {
        for item in feed.items.as_slice() {
            groups[index_of(item.project.as_ref())]
                .entries
                .push(DetailsEntry {
                    key: DetailsEntryKey::Item {
                        app: feed.app.clone(),
                        item: item.id.clone(),
                    },
                    kind: DetailsEntryKind::Item {
                        app: feed.app.clone(),
                    },
                    rank: DetailsRank {
                        urgency: item.state.into(),
                        since: item.since,
                    },
                });
        }
    }
    groups.retain(|group| group.project.is_some() || !group.entries.is_empty());
    for group in &mut groups {
        group.entries.sort_by_key(DetailsEntry::listing_order);
    }
    groups.sort_by_key(|group| {
        (
            group.entries.is_empty(),
            group.entries.first().map(DetailsEntry::listing_order),
        )
    });
    groups
        .into_iter()
        .map(|group| DetailsProjectGroup {
            project: group.project.cloned(),
            entries: group.entries,
        })
        .collect()
}

/// The header's apps in configuration order, each with its freshest mark and how many of its
/// items need the user.
pub(crate) fn details_apps(listed: &[ListedApp], feeds: &[AppFeed]) -> Vec<DetailsApp> {
    listed
        .iter()
        .map(|app| {
            let feed = feeds.iter().find(|feed| feed.app == app.id);
            DetailsApp {
                id: app.id.clone(),
                name: app.name.clone(),
                icon: feed
                    .and_then(|feed| feed.icon.clone())
                    .or_else(|| app.icon.clone()),
                needs_you: feed.map_or(0, |feed| feed.items.counts().needs_you),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus, RemoteHost,
        agents::{
            AgentFailure, AgentStatus, AgentStatuses, AgentText, AgentTime, RemoteHostAgents,
            RemoteHostAgentsObservation,
        },
        apps::{
            AppLink, AppName,
            items::{
                AppFeedState, AppIcon, AppIconFormat, AppItem, AppItemDetail, AppItemState,
                AppItemTitle, AppItems,
            },
        },
    };

    use super::*;
    use crate::views::{
        agents::agent_row::test_agent, apps::api::list_apps::ListedAppState,
        details::details_labels::test_rounds,
    };

    fn groups_for_agents(
        projects: &[Project],
        agents: Option<&AgentsSnapshot>,
        apps: &[AppFeed],
    ) -> Vec<DetailsProjectGroup> {
        let threads = agents
            .map(|snapshot| {
                crate::views::agents::agent_threads::list_threads(
                    snapshot,
                    None,
                    &mimux_models::agents::thread_zones::LocalReviews::default(),
                )
            })
            .unwrap_or_default();
        super::details_groups(projects, &members(projects), &threads, apps)
    }

    /// Profile members listing every project in `projects`, in its order.
    fn members(projects: &[Project]) -> Vec<ProfileProject> {
        projects
            .iter()
            .map(|project| ProfileProject::new(project.id().clone()))
            .collect()
    }

    /// A project whose ID is the first three letters of its sessions' name, uppercase.
    fn project(session: &str) -> Project {
        project_with_id(&session[..3].to_uppercase(), session)
    }

    fn project_with_id(id: &str, session: &str) -> Project {
        Project::new(
            ProjectId::try_new(id.to_owned()).unwrap(),
            ProjectName::try_new(session.to_owned()).unwrap(),
            ProjectMuxSessionName::try_new(session.to_owned()).unwrap(),
            ProjectPath::try_new(format!("/work/{session}").into()).unwrap(),
            None,
            ProjectStatus::Active,
        )
    }

    fn minutes(minutes: i64) -> AgentTime {
        AgentTime::from_unix_micros(minutes * 60_000_000)
    }

    fn agent(session: &str, activity: AgentActivity, since_minute: i64) -> AgentStatus {
        AgentStatus {
            activity_changed_at: minutes(since_minute),
            turn_started_at: Some(minutes(since_minute)),
            ..test_agent(session, activity)
        }
    }

    fn waiting() -> AgentActivity {
        AgentActivity::Waiting(AgentPending::Input(
            AgentText::from_text("Continue?").unwrap(),
        ))
    }

    fn feed(app: &str, items: &[(&str, AppItemState, Option<&str>, Option<i64>)]) -> AppFeed {
        let mut held = AppItems::new(Some(test_rounds()));
        for (id, state, project, since) in items {
            held.push(AppItem {
                id: AppItemId::try_new((*id).to_owned()).unwrap(),
                title: AppItemTitle::try_new(format!("Round {id}")).unwrap(),
                detail: AppItemDetail::default(),
                state: *state,
                since: since.map(minutes),
                path: None,
                link: AppLink::try_new(format!("rounds/{id}/")).unwrap(),
                project: project.map(|id| ProjectId::try_new(id.to_owned()).unwrap()),
            })
            .unwrap();
        }
        AppFeed {
            app: AppId::try_new(app.to_owned()).unwrap(),
            state: AppFeedState::Following,
            icon: None,
            items: held,
        }
    }

    fn snapshot(local: Vec<AgentStatus>, gus: Vec<AgentStatus>) -> AgentsSnapshot {
        AgentsSnapshot {
            local: AgentStatuses::try_new(local).unwrap(),
            remote_hosts: vec![RemoteHostAgents {
                host: RemoteHost::try_new("gus".to_owned()).unwrap(),
                connection: mimux_models::RemoteHostConnection::default(),
                observation: RemoteHostAgentsObservation::Observed(
                    AgentStatuses::try_new(gus).unwrap(),
                ),
            }],
        }
    }

    fn layout(groups: &[DetailsProjectGroup]) -> Vec<(Option<String>, Vec<String>)> {
        groups
            .iter()
            .map(|group| {
                (
                    group.key().map(|id| id.to_string()),
                    group
                        .entries
                        .iter()
                        .map(|entry| match &entry.key {
                            DetailsEntryKey::Agent(key) => key
                                .thread
                                .conversation
                                .to_string()
                                .replace("conversation-", ""),
                            DetailsEntryKey::Item { item, .. } => item.as_ref().to_owned(),
                        })
                        .collect(),
                )
            })
            .collect()
    }

    #[test]
    fn projects_hold_their_agents_and_items_most_urgent_first_beside_other() {
        let projects = [project("atlas"), project("lumen"), project("quill")];
        let agents = snapshot(
            vec![
                agent("atlas", AgentActivity::Working, 3),
                agent("atlas-2", waiting(), 1),
                agent("scratch", AgentActivity::Done(None), 2),
            ],
            vec![agent("lumen", AgentActivity::Working, 5)],
        );
        let apps = [feed(
            "heron",
            &[
                ("atl-1", AppItemState::NeedsYou, Some("ATL"), Some(13)),
                ("chime", AppItemState::NeedsYou, None, Some(1)),
                ("gone", AppItemState::Done, Some("PAU"), None),
            ],
        )];
        let groups = groups_for_agents(&projects, Some(&agents), &apps);
        assert_eq!(
            layout(&groups),
            [
                (
                    Some("ATL".to_owned()),
                    vec!["atlas-2".to_owned(), "atl-1".to_owned(), "atlas".to_owned()]
                ),
                (
                    None,
                    vec!["chime".to_owned(), "scratch".to_owned(), "gone".to_owned()]
                ),
                (Some("LUM".to_owned()), vec!["lumen".to_owned()]),
                (Some("QUI".to_owned()), vec![]),
            ],
            "Other takes unmatched activity, and idle projects remain available on Home"
        );
        assert_eq!(groups[0].needs_you(), 2);
    }

    #[test]
    fn review_sits_between_needs_you_and_working_and_closed_leaves_the_project() {
        use mimux_models::agents::thread_zones::{LocalReview, LocalReviews};

        use crate::views::agents::agent_threads::list_threads;

        let projects = [project("atlas")];
        let waiting = agent("atlas", waiting(), 1);
        let done = agent("atlas-2", AgentActivity::Done(None), 4);
        let working = agent("atlas-3", AgentActivity::Working, 2);
        let closed = agent("atlas-4", AgentActivity::Done(None), 5);
        let mut reviews = LocalReviews::default();
        reviews.record(
            closed.thread.clone(),
            LocalReview::Closed {
                revision: closed.activity_revision,
                at: minutes(6),
            },
        );
        let agents = snapshot(vec![working, closed, done, waiting], Vec::new());
        let threads = list_threads(&agents, None, &reviews);
        let apps = [feed(
            "heron",
            &[("pick", AppItemState::Done, Some("ATL"), Some(9))],
        )];
        let groups = details_groups(&projects, &members(&projects), &threads, &apps);
        assert_eq!(
            layout(&groups),
            [(
                Some("ATL".to_owned()),
                vec![
                    "atlas".to_owned(),
                    "atlas-2".to_owned(),
                    "atlas-3".to_owned(),
                    "pick".to_owned()
                ]
            )]
        );
        assert_eq!(
            groups[0]
                .entries
                .iter()
                .map(DetailsEntry::urgency)
                .collect::<Vec<_>>(),
            [
                DetailsUrgency::NeedsYou,
                DetailsUrgency::ToReview,
                DetailsUrgency::Working,
                DetailsUrgency::Settled
            ]
        );
    }

    #[test]
    fn projects_order_by_their_first_entry_as_the_agents_sidebar_lists_it() {
        let projects = [
            project("idle"),
            project("quill"),
            project("kestrel"),
            project("harbor"),
            project("falcon"),
            project("ember"),
            project("dune"),
        ];
        let failed = AgentActivity::Errored(AgentFailure {
            kind: AgentText::from_text("overloaded").unwrap(),
            message: None,
        });
        let agents = snapshot(
            vec![
                agent("falcon", failed, 1),
                agent("ember", AgentActivity::Done(None), 4),
                agent("dune", AgentActivity::Done(None), 6),
            ],
            Vec::new(),
        );
        let apps = [feed(
            "heron",
            &[
                ("q", AppItemState::Working, Some("QUI"), Some(1)),
                ("h", AppItemState::NeedsYou, Some("HAR"), Some(1)),
                ("k", AppItemState::NeedsYou, Some("KES"), Some(9)),
            ],
        )];
        let groups = groups_for_agents(&projects, Some(&agents), &apps);
        let keys: Vec<_> = groups
            .iter()
            .map(|group| group.key().unwrap().to_string())
            .collect();
        assert_eq!(
            keys,
            ["HAR", "KES", "FAL", "DUN", "EMB", "QUI", "IDL"],
            "the longest waiting first and failed turns after everything waiting, then the \
             latest to review, then the longest working, with idle projects last"
        );
    }

    #[test]
    fn home_lists_only_the_profiles_unpaused_projects_and_files_the_rest_under_other() {
        let paused = project("paused");
        let paused = Project::new(
            paused.id().clone(),
            paused.display_name().clone(),
            paused.mux_session_name().clone(),
            paused.path().clone(),
            None,
            ProjectStatus::Paused,
        );
        let catalog = [
            project("aaa"),
            paused,
            project("bbb"),
            project("ccc"),
            project_with_id("CCX", "ccc-2"),
        ];
        let members = ["CCC", "PAU", "AAA"]
            .map(|id| ProfileProject::new(ProjectId::try_new(id.to_owned()).unwrap()));
        let agents = snapshot(
            vec![
                agent("bbb", AgentActivity::Working, 1),
                agent("ccc-2", AgentActivity::Working, 2),
                agent("paused", AgentActivity::Working, 3),
            ],
            Vec::new(),
        );
        let threads = crate::views::agents::agent_threads::list_threads(
            &agents,
            None,
            &mimux_models::agents::thread_zones::LocalReviews::default(),
        );
        let apps = [feed(
            "heron",
            &[("pick", AppItemState::NeedsYou, Some("BBB"), Some(4))],
        )];
        assert_eq!(
            layout(&details_groups(&catalog, &members, &threads, &apps)),
            [
                (
                    None,
                    vec![
                        "pick".to_owned(),
                        "bbb".to_owned(),
                        "ccc-2".to_owned(),
                        "paused".to_owned()
                    ]
                ),
                (Some("CCC".to_owned()), vec![]),
                (Some("AAA".to_owned()), vec![]),
            ],
            "ccc-2 belongs to its own project outside the profile, not to ccc's sessions"
        );
    }

    #[test]
    fn project_headings_name_the_most_urgent_agent_and_count_the_rest() {
        use DetailsSummaryTone::{Danger, Plain, Warning};

        let projects = [project("atlas"), project("harbor"), project("kestrel")];
        let failed = AgentActivity::Errored(AgentFailure {
            kind: AgentText::from_text("overloaded").unwrap(),
            message: None,
        });
        let agents = snapshot(
            vec![
                agent("atlas-2", waiting(), 1),
                agent("atlas-3", waiting(), 2),
                agent("atlas", AgentActivity::Working, 3),
                agent("harbor", failed, 3),
                agent("kestrel", AgentActivity::Done(None), 4),
            ],
            Vec::new(),
        );
        let apps = [feed(
            "heron",
            &[
                ("atl-1", AppItemState::NeedsYou, Some("ATL"), Some(13)),
                ("kes-1", AppItemState::NeedsYou, Some("KES"), Some(1)),
            ],
        )];
        let groups = groups_for_agents(&projects, Some(&agents), &apps);
        let lines: Vec<_> = groups
            .iter()
            .map(|group| {
                group
                    .summary(Locale::en, |_| Some(test_rounds()))
                    .into_iter()
                    .map(|segment| (segment.text, segment.tone))
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(
            lines,
            [
                vec![
                    ("atlas-2 needs input".to_owned(), Warning),
                    ("1 agent needs you".to_owned(), Warning),
                    ("1 round waiting".to_owned(), Warning),
                    ("1 working".to_owned(), Plain),
                ],
                vec![
                    ("1 round waiting".to_owned(), Warning),
                    ("1 to review".to_owned(), Plain),
                ],
                vec![("harbor's turn failed".to_owned(), Danger)],
            ]
        );
    }

    #[test]
    fn the_header_counts_each_apps_waiting_items_with_its_freshest_mark() {
        let listed_icon = AppIcon::try_new(AppIconFormat::Svg, b"<svg/>".to_vec()).unwrap();
        let listed = |id: &str| ListedApp {
            id: AppId::try_new(id.to_owned()).unwrap(),
            name: AppName::try_new(id.to_owned()).unwrap(),
            start_command: None,
            state: ListedAppState::Ready,
            icon: Some(listed_icon.clone()),
        };
        let mut heron = feed(
            "heron",
            &[
                ("a", AppItemState::NeedsYou, Some("ATL"), None),
                ("b", AppItemState::NeedsYou, None, None),
                ("c", AppItemState::Done, None, None),
            ],
        );
        let fresh_icon = AppIcon::try_new(AppIconFormat::Svg, b"<svg></svg>".to_vec()).unwrap();
        heron.icon = Some(fresh_icon.clone());
        let apps = details_apps(&[listed("heron"), listed("kestrel")], &[heron]);
        let shown: Vec<_> = apps
            .iter()
            .map(|app| (app.id.to_string(), app.needs_you, app.icon.clone()))
            .collect();
        assert_eq!(
            shown,
            [
                ("heron".to_owned(), 2, Some(fresh_icon)),
                ("kestrel".to_owned(), 0, Some(listed_icon)),
            ]
        );
    }

    #[test]
    fn idle_projects_do_not_hide_activity_loading_or_unavailable_sources() {
        let atlas = [project("atlas")];
        let groups = details_groups(&atlas, &members(&atlas), &[], &[]);
        assert_eq!(
            DetailsScreenState::new(
                &DetailsSource::<()>::Loading,
                &DetailsSource::<()>::Unavailable,
                &groups
            ),
            DetailsScreenState::Loading
        );
        assert_eq!(
            DetailsScreenState::new(
                &DetailsSource::<()>::Unavailable,
                &DetailsSource::<()>::Unavailable,
                &groups
            ),
            DetailsScreenState::Unavailable
        );
        assert_eq!(
            DetailsScreenState::new(
                &DetailsSource::Known(()),
                &DetailsSource::<()>::Unavailable,
                &groups
            ),
            DetailsScreenState::Empty
        );
        let groups = details_groups(
            &atlas,
            &members(&atlas),
            &[],
            &[feed(
                "heron",
                &[("pick", AppItemState::NeedsYou, Some("ATL"), None)],
            )],
        );
        assert_eq!(
            DetailsScreenState::new(
                &DetailsSource::<()>::Loading,
                &DetailsSource::Known(()),
                &groups
            ),
            DetailsScreenState::Listed
        );
        assert_eq!(
            DetailsScreenState::new(
                &DetailsSource::<()>::Unavailable,
                &DetailsSource::Known(()),
                &groups
            ),
            DetailsScreenState::Listed
        );
    }
}
