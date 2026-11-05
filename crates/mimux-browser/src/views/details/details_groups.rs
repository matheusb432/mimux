//! What the Details screen lists: each project with its agents and apps' items, in the shared
//! Details order, Other last, what each folded project's row says, and the apps its header offers.

use std::collections::HashMap;

use leptos_i18n::td_string;
use mimux_i18n::Locale;
use mimux_models::{
    Profile, ProfileProject, Project, ProjectId, SessionName,
    agents::{AgentActivity, AgentKey, AgentPending, AgentsSnapshot},
    apps::{
        AppId,
        items::{AppFeed, AppItemCountLabel, AppItemId, AppItemsSummary},
    },
    details::{DetailsGroup, DetailsRank, DetailsUrgency, order_details},
};

use super::{
    app_items_feed::AppItemsFeed,
    details_app_buttons::DetailsApp,
    details_labels::{agents_text, items_text, need_you_text},
    details_project::{DetailsSummarySegment, DetailsSummaryTone},
    details_row::{DetailsRowState, DetailsTally},
};
use crate::views::{
    agents::agents_feed::{AgentCounts, AgentsFeed},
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
        AgentsFeed::Known(snapshot) => DetailsSource::Known(snapshot),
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

/// What Home's row says, from what each source holds: whatever is known counts, so a source that
/// is slow or missing never hides the other's.
pub(crate) fn details_row_state(
    agents: DetailsSource<AgentCounts>,
    apps: DetailsSource<&[AppItemsSummary]>,
) -> DetailsRowState {
    if !agents.is_known() && !apps.is_known() {
        return if agents.is_loading() || apps.is_loading() {
            DetailsRowState::Loading
        } else {
            DetailsRowState::Unavailable
        };
    }
    let mut tally = DetailsTally::default();
    if let DetailsSource::Known(counts) = agents {
        tally.agents_need_you = counts.needs_owner;
        tally.working = counts.working;
        tally.done = counts.done;
    }
    if let DetailsSource::Known(summaries) = apps {
        for summary in summaries {
            tally
                .apps_need_you
                .push((summary.counts.needs_you, summary.count_label.clone()));
            tally.working += summary.counts.working;
            tally.done += summary.counts.done;
        }
    }
    DetailsRowState::Known(tally)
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
        if !groups.is_empty() {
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

/// What an agent that needs its owner asks, as its project's folded row names it.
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

    /// The folded row's line: the most urgent entry named when it is an agent that needs its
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

/// The active projects in Home's order: the active profile's first, in its order, then the rest
/// of the catalog in its order.
pub(crate) fn home_projects(catalog: &[Project], profile: Option<&Profile>) -> Vec<Project> {
    let profile_order: Vec<&ProjectId> = profile
        .map(|profile| profile.projects().iter().map(ProfileProject::id).collect())
        .unwrap_or_default();
    let mut projects: Vec<_> = catalog
        .iter()
        .filter(|project| project.is_active())
        .cloned()
        .collect();
    projects.sort_by_key(|project| {
        profile_order
            .iter()
            .position(|id| *id == project.id())
            .unwrap_or(usize::MAX)
    });
    projects
}

/// Files each agent under the project whose sessions it runs in, and each app's item under the
/// project mimux matched it to, among `projects` in Home's order; the rest go under Other. Groups
/// then order as the shared Details order says, and the first is the one that opens on arrival.
pub(crate) fn details_groups(
    projects: &[Project],
    agents: Option<&AgentsSnapshot>,
    apps: &[AppFeed],
) -> Vec<DetailsProjectGroup> {
    let mut groups: Vec<DetailsGroup<&Project, DetailsEntry>> = projects
        .iter()
        .map(|project| DetailsGroup {
            project: Some(project),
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
    for agent in agents.iter().flat_map(|snapshot| snapshot.hosted_agents()) {
        let project = project_for_session(projects, &agent.session()).map(Project::id);
        groups[index_of(project)].entries.push(DetailsEntry {
            key: DetailsEntryKey::Agent(agent.key()),
            kind: DetailsEntryKind::Agent {
                session: agent.status.session.clone(),
                request: AgentRequest::new(&agent.status.activity),
            },
            rank: DetailsRank {
                urgency: agent.status.summary_state().into(),
                since: Some(agent.since()),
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
    order_details(groups, |entry| entry.rank)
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

    /// A project whose ID is the first three letters of its sessions' name, uppercase.
    fn project(session: &str) -> Project {
        Project::new(
            ProjectId::try_new(session[..3].to_uppercase()).unwrap(),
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
    fn projects_hold_their_agents_and_items_most_urgent_first_with_other_last() {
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
        let groups = details_groups(&projects, Some(&agents), &apps);
        assert_eq!(
            layout(&groups),
            [
                (
                    Some("ATL".to_owned()),
                    vec!["atlas-2".to_owned(), "atl-1".to_owned(), "atlas".to_owned()]
                ),
                (Some("LUM".to_owned()), vec!["lumen".to_owned()]),
                (
                    None,
                    vec!["chime".to_owned(), "scratch".to_owned(), "gone".to_owned()]
                ),
            ],
            "Other takes unmatched agents and items, and a project nobody lists folds away"
        );
        assert_eq!(groups[0].needs_you(), 2);
    }

    #[test]
    fn the_most_urgent_project_opens_first_and_ties_keep_homes_order() {
        let projects = [project("quill"), project("kestrel"), project("harbor")];
        let apps = [feed(
            "heron",
            &[
                ("q", AppItemState::Working, Some("QUI"), Some(1)),
                ("h", AppItemState::NeedsYou, Some("HAR"), Some(1)),
                ("k", AppItemState::NeedsYou, Some("KES"), Some(9)),
            ],
        )];
        let groups = details_groups(&projects, None, &apps);
        let keys: Vec<_> = groups
            .iter()
            .map(|group| group.key().unwrap().to_string())
            .collect();
        assert_eq!(keys, ["KES", "HAR", "QUI"]);
    }

    #[test]
    fn home_order_puts_the_profiles_projects_first_and_leaves_paused_ones_out() {
        let paused = project("paused");
        let paused = Project::new(
            paused.id().clone(),
            paused.display_name().clone(),
            paused.mux_session_name().clone(),
            paused.path().clone(),
            None,
            ProjectStatus::Paused,
        );
        let catalog = [project("aaa"), paused, project("bbb"), project("ccc")];
        let profile = Profile::try_new(
            mimux_models::ProfileId::try_new(1).unwrap(),
            mimux_models::ProfileName::try_new("Work".to_owned()).unwrap(),
            ["CCC", "PAU"].map(|id| ProjectId::try_new(id.to_owned()).unwrap()),
            mimux_models::ProfileFileFilter::ProfileProjects,
            mimux_models::profiles::appearance::ProfileAppearance::try_new(
                "folder-git-2",
                "#f47700",
            )
            .unwrap(),
        )
        .unwrap();
        let ordered: Vec<_> = home_projects(&catalog, Some(&profile))
            .iter()
            .map(|project| project.id().to_string())
            .collect();
        assert_eq!(ordered, ["CCC", "AAA", "BBB"]);
    }

    #[test]
    fn a_folded_row_names_its_most_urgent_agent_and_counts_the_rest() {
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
        let groups = details_groups(&projects, Some(&agents), &apps);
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
                vec![("harbor's turn failed".to_owned(), Danger)],
                vec![
                    ("1 round waiting".to_owned(), Warning),
                    ("1 done".to_owned(), Plain),
                ],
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
    fn home_counts_whatever_is_known_and_loads_only_while_nothing_is() {
        let counts = AgentCounts {
            needs_owner: 1,
            working: 2,
            done: 0,
        };
        let heron = AppItemsSummary::new(&feed(
            "heron",
            &[
                ("a", AppItemState::NeedsYou, None, None),
                ("b", AppItemState::Done, None, None),
            ],
        ));
        assert_eq!(
            details_row_state(
                DetailsSource::Known(counts),
                DetailsSource::Known(&[heron])
            ),
            DetailsRowState::Known(DetailsTally {
                agents_need_you: 1,
                apps_need_you: vec![(1, Some(test_rounds()))],
                working: 2,
                done: 1,
            })
        );
        assert_eq!(
            details_row_state(DetailsSource::Unavailable, DetailsSource::Loading),
            DetailsRowState::Loading
        );
        assert_eq!(
            details_row_state(DetailsSource::Unavailable, DetailsSource::Unavailable),
            DetailsRowState::Unavailable
        );
        assert!(matches!(
            details_row_state(DetailsSource::Known(counts), DetailsSource::Loading),
            DetailsRowState::Known(_)
        ));
    }
}
