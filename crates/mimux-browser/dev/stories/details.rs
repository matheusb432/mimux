//! Home project activity with invented projects, agents, and rounds.

mod thread_lifecycle;

use std::collections::HashSet;

use holt_book::{story, variant};
use leptos::prelude::*;
use mimux_models::{
    RemoteHost, SessionName,
    agents::{
        AgentActivity, AgentActivityRevision, AgentContextUse, AgentConversationId, AgentHarness,
        AgentPending, AgentQuestion, AgentQuestions, AgentStatus, AgentStep, AgentTask,
        AgentTaskId, AgentTaskSummary, AgentText, AgentThreadKey, AgentTime, AgentToolName,
        AgentTypedAnswer,
    },
    apps::{
        AppId, AppName,
        items::{AppIcon, AppIconFormat, AppItemState},
    },
    terminal_activity::TerminalPaneId,
};

use crate::{
    preview::ComponentPreview,
    shared::ui::{
        app_bar::AppBar,
        icon_tile::{IconTile, IconTileSize, IconTileTone},
        lucide_icon::LucideIcon,
        screen_body::{ScreenBody, ScreenBodyPresentation},
        status_state::{StatusState, StatusStateVariant},
    },
    views::{
        agents::agent_row::{AgentRow, AgentRowActions, ListedAgent},
        details::{
            app_item_row::AppItemRow,
            details_app_buttons::{DetailsApp, DetailsAppButtons},
            details_labels::item_since_text,
            details_project::{DetailsProject, DetailsSummarySegment, DetailsSummaryTone},
        },
    },
};

/// An invented app's mark.
const APP_ICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16" rx="4" fill="#1e3a8a"/><path d="M3 9.5 8 4l5 5.5" fill="none" stroke="#fbbf24" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/><circle cx="8" cy="11.5" r="1.5" fill="#fbbf24"/></svg>"##;
const NOW_MICROS: i64 = 1_793_746_800_000_000;
const MINUTE_MICROS: i64 = 60_000_000;

fn app_icon() -> Option<AppIcon> {
    AppIcon::try_new(AppIconFormat::Svg, APP_ICON_SVG.as_bytes().to_vec()).ok()
}

fn text(value: &str) -> Option<AgentText> {
    AgentText::from_text(value)
}

fn minutes_ago(minutes: i64) -> AgentTime {
    AgentTime::from_unix_micros(NOW_MICROS - minutes * MINUTE_MICROS)
}

fn step(tool: &str, summary: &str) -> Option<AgentStep> {
    Some(AgentStep {
        tool: AgentToolName::from_text(tool)?,
        summary: Some(text(summary)?),
    })
}

fn agent(
    session: &str,
    host: Option<&str>,
    activity: AgentActivity,
    minutes: i64,
) -> Option<Box<ListedAgent>> {
    let working = matches!(activity, AgentActivity::Working);
    Some(Box::new(ListedAgent {
        host: host.and_then(|host| RemoteHost::try_new(host.to_owned()).ok()),
        status: AgentStatus {
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new(format!("story-{session}")).ok()?,
            },
            session: SessionName::try_new(session.to_owned()).ok()?,
            pane: TerminalPaneId::new(1),
            activity,
            activity_revision: AgentActivityRevision::new(1),
            step: if working {
                step("Bash", "cargo nextest run -p atlas-store")
            } else {
                None
            },
            turn_started_at: Some(minutes_ago(minutes)),
            activity_changed_at: minutes_ago(minutes),
            context: AgentContextUse::try_new(41).ok(),
            tasks: Vec::new(),
            running_tool: None,
            answering: false,
            live_subagents: 0,
            live_subagent_types: Vec::new(),
            prompt_cache: None,
            context_tokens: None,
            title: None,
            claude_home: None,
            silent_since: None,
            typed_answer: None,
        },
    }))
}

fn permission() -> Option<AgentActivity> {
    Some(AgentActivity::Waiting(AgentPending::Permission(step(
        "Bash",
        "just test -p upload --features resume",
    )?)))
}

fn question() -> Option<AgentActivity> {
    let question = AgentQuestion::try_new(
        None,
        text("How should existing pipelines move to explicit stages?")?,
        false,
        vec![
            text("Keep a shim for one release")?,
            text("Rewrite every caller now")?,
        ],
    )
    .ok()?;
    Some(AgentActivity::Waiting(AgentPending::Questions(
        AgentQuestions::try_new(vec![question]).ok()?,
    )))
}

/// Two questions in one dialog, so only the session or a whole answer settles them.
fn questions() -> Option<AgentActivity> {
    let question = |text_raw: &str, options: [&str; 2]| {
        AgentQuestion::try_new(
            None,
            text(text_raw)?,
            false,
            options.into_iter().map(text).collect::<Option<Vec<_>>>()?,
        )
        .ok()
    };
    Some(AgentActivity::Waiting(AgentPending::Questions(
        AgentQuestions::try_new(vec![
            question(
                "Which tables should the backfill cover first?",
                ["Ledger entries", "Account balances"],
            )?,
            question(
                "Which batch size should each step use?",
                ["1,000 rows", "10,000 rows"],
            )?,
        ])
        .ok()?,
    )))
}

/// `listed` with an answer typed into its question dialog, which stays open.
fn with_typed_answer(listed: Option<Box<ListedAgent>>) -> Option<Box<ListedAgent>> {
    let mut listed = listed?;
    listed.status.typed_answer = Some(AgentTypedAnswer::new(minutes_ago(1)));
    Some(listed)
}

fn input() -> Option<AgentActivity> {
    Some(AgentActivity::Waiting(AgentPending::Input(text(
        "Which staging database should the migration run against?",
    )?)))
}

fn with_task(listed: Option<Box<ListedAgent>>, id: &str, title: &str) -> Option<Box<ListedAgent>> {
    let mut listed = listed?;
    listed.status.tasks = vec![AgentTask {
        id: AgentTaskId::try_new(id.to_owned()).ok()?,
        summary: Some(AgentTaskSummary {
            title: text(title)?,
            status: text("in progress")?,
        }),
    }];
    Some(listed)
}

#[derive(Clone)]
enum StoryEntry {
    /// `None` only if the invented agent breaks a model rule.
    Agent(Option<Box<ListedAgent>>),
    Round {
        title: &'static str,
        detail: &'static str,
        state: AppItemState,
        minutes: i64,
    },
}

#[derive(Clone)]
struct StoryProject {
    name: &'static str,
    /// Its mark's glyph and color; `None` for Other.
    mark: Option<(icondata::Icon, &'static str)>,
    summary: Vec<(&'static str, DetailsSummaryTone)>,
    needs_you: usize,
    entries: Vec<StoryEntry>,
}

fn round(title: &'static str, detail: &'static str, minutes: i64) -> StoryEntry {
    StoryEntry::Round {
        title,
        detail,
        state: AppItemState::NeedsYou,
        minutes,
    }
}

fn atlas() -> StoryProject {
    use DetailsSummaryTone::{Plain, Warning};
    StoryProject {
        name: "atlas",
        mark: Some((icondata::LuGlobe, "#ffad66")),
        summary: vec![
            ("atlas-2 wants permission", Warning),
            ("1 round waiting", Warning),
            ("1 working", Plain),
        ],
        needs_you: 2,
        entries: vec![
            StoryEntry::Agent(with_task(
                permission().and_then(|activity| agent("atlas-2", None, activity, 14)),
                "ATL-0142",
                "Resume interrupted uploads",
            )),
            round(
                "Upload progress ring, round 2",
                "atl-0150/2@gus · 4 groups",
                1,
            ),
            StoryEntry::Agent(agent("atlas", None, AgentActivity::Working, 6)),
        ],
    }
}

fn lumen() -> StoryProject {
    use DetailsSummaryTone::{Plain, Warning};
    StoryProject {
        name: "lumen",
        mark: Some((icondata::LuSun, "#73d0ff")),
        summary: vec![
            ("lumen asks a question", Warning),
            ("2 agents need you", Warning),
            ("1 working", Plain),
        ],
        needs_you: 3,
        entries: vec![
            StoryEntry::Agent(
                question().and_then(|activity| agent("lumen", Some("gus"), activity, 5)),
            ),
            StoryEntry::Agent(input().and_then(|activity| agent("lumen-2", None, activity, 3))),
            StoryEntry::Agent(with_typed_answer(
                questions().and_then(|activity| agent("lumen-4", None, activity, 2)),
            )),
            StoryEntry::Agent(agent("lumen-3", Some("gus"), AgentActivity::Working, 1)),
        ],
    }
}

fn kestrel() -> StoryProject {
    use DetailsSummaryTone::{Plain, Warning};
    StoryProject {
        name: "kestrel",
        mark: Some((icondata::LuBird, "#f28779")),
        summary: vec![("1 round waiting", Warning), ("1 done", Plain)],
        needs_you: 1,
        entries: vec![
            round(
                "Footsteps on gravel, round 3",
                "kes-0097/3 · 1 of 3 picked",
                18,
            ),
            StoryEntry::Round {
                title: "Wind through reeds, round 1",
                detail: "kes-0101/1 · sent",
                state: AppItemState::Done,
                minutes: 40,
            },
        ],
    }
}

fn quill() -> StoryProject {
    StoryProject {
        name: "quill",
        mark: Some((icondata::LuFeather, "#d5ff80")),
        summary: vec![
            ("1 working", DetailsSummaryTone::Plain),
            ("1 done", DetailsSummaryTone::Plain),
        ],
        needs_you: 0,
        entries: vec![
            StoryEntry::Agent(agent("quill", None, AgentActivity::Working, 14)),
            StoryEntry::Agent(agent("quill-2", None, AgentActivity::Done(None), 3)),
        ],
    }
}

fn other() -> StoryProject {
    StoryProject {
        name: "Other",
        mark: None,
        summary: vec![("1 round waiting", DetailsSummaryTone::Warning)],
        needs_you: 1,
        entries: vec![round(
            "Notification chime, round 1",
            "chime-0004/1@gus · 2 groups",
            125,
        )],
    }
}

fn heron(needs_you: usize) -> Option<DetailsApp> {
    story_app("heron", "Heron", needs_you)
}

fn story_app(id: &str, name: &str, needs_you: usize) -> Option<DetailsApp> {
    Some(DetailsApp {
        id: AppId::try_new(id.to_owned()).ok()?,
        name: AppName::try_new(name.to_owned()).ok()?,
        icon: (id == "heron").then(app_icon).flatten(),
        needs_you,
    })
}

/// What the screen shows under its header.
#[derive(Clone)]
enum StoryBody {
    Status(&'static str, StatusStateVariant),
    Projects { projects: Vec<StoryProject> },
}

#[component]
fn DetailsScreenDemo(
    body: StoryBody,
    #[prop(optional)] apps: Vec<Option<DetailsApp>>,
    #[prop(optional)] wide: bool,
) -> impl IntoView {
    view! {
        <ComponentPreview wide>
            <div data-component-preview-fill data-details-story>
                <AppBar title="Home">
                    <div class="home-apps">
                        <DetailsAppButtons
                            apps=Signal::stored(apps.into_iter().flatten().collect())
                            on_open=Callback::new(|_| {})
                        />
                    </div>
                </AppBar>
                <ScreenBody presentation=ScreenBodyPresentation::Picker>
                    {match body {
                        StoryBody::Status(message, variant) => {
                            view! { <StatusState message variant /> }.into_any()
                        }
                        StoryBody::Projects { projects } => {
                            view! { <StoryProjects projects /> }.into_any()
                        }
                    }}
                </ScreenBody>
            </div>
        </ComponentPreview>
    }
}

#[component]
fn StoryProjects(projects: Vec<StoryProject>) -> impl IntoView {
    let rows = AgentRowActions {
        now: RwSignal::new(AgentTime::from_unix_micros(NOW_MICROS)).read_only(),
        answering: Signal::stored(HashSet::new()),
        open: Callback::new(|_| {}),
        answer: Callback::new(|_| {}),
    };
    view! {
        <div class="details-list">
            {projects
                .into_iter()
                .map(|project| {
                    let mark = match project.mark {
                        Some((icon, color)) => {
                            ViewFn::from(move || {
                                view! {
                                    <IconTile
                                        size=IconTileSize::Standard
                                        tone=IconTileTone::Neutral
                                    >
                                        <span style:color=color style:display="grid">
                                            <LucideIcon icon size=20 />
                                        </span>
                                    </IconTile>
                                }
                            })
                        }
                        None => {
                            ViewFn::from(|| {
                                view! {
                                    <IconTile
                                        size=IconTileSize::Standard
                                        tone=IconTileTone::Neutral
                                    >
                                        <LucideIcon icon=icondata::LuInbox size=20 />
                                    </IconTile>
                                }
                            })
                        }
                    };
                    let summary: Vec<_> = project
                        .summary
                        .iter()
                        .map(|(text, tone)| DetailsSummarySegment {
                            text: (*text).to_owned(),
                            tone: *tone,
                        })
                        .collect();
                    let entries = project.entries.clone();
                    view! {
                        <DetailsProject
                            mark
                            name=project.name.to_owned()
                            summary=summary
                            needs_you=project.needs_you
                            has_entries=!entries.is_empty()
                            on_open=project.mark.map(|_| Callback::new(|()| {}))
                        >
                            {entries
                                .clone()
                                .into_iter()
                                .map(|entry| view! { <StoryEntryRow entry rows /> })
                                .collect_view()}
                        </DetailsProject>
                    }
                })
                .collect_view()}
        </div>
    }
}

#[component]
fn StoryEntryRow(entry: StoryEntry, rows: AgentRowActions) -> impl IntoView {
    match entry {
        StoryEntry::Agent(agent) => agent
            .map(|agent| {
                let agent = *agent;
                let key = agent.hosted().key();
                view! { <AgentRow agent key rows /> }
            })
            .into_any(),
        StoryEntry::Round {
            title,
            detail,
            state,
            minutes,
        } => {
            let since = item_since_text(
                mimux_i18n::Locale::en,
                state,
                mimux_models::agents::AgentElapsed::between(
                    minutes_ago(minutes),
                    AgentTime::from_unix_micros(NOW_MICROS),
                ),
            );
            view! {
                <AppItemRow
                    icon=Signal::stored(app_icon())
                    title=title.to_owned()
                    detail=detail.to_owned()
                    state
                    since=Signal::stored(Some(since))
                    on_open=Callback::new(|()| {})
                />
            }
            .into_any()
        }
    }
}

fn all_projects() -> Vec<StoryProject> {
    vec![atlas(), lumen(), kestrel(), quill(), other()]
}

#[variant]
fn mixed() -> AnyView {
    view! {
        <DetailsScreenDemo
            body=StoryBody::Projects {
                projects: all_projects(),
            }
            apps=vec![heron(3)]
        />
    }
    .into_any()
}

#[variant]
fn mixed_on_desktop() -> AnyView {
    view! {
        <DetailsScreenDemo
            body=StoryBody::Projects {
                projects: all_projects(),
            }
            apps=vec![heron(3)]
            wide=true
        />
    }
    .into_any()
}

/// The project without activity, which renders as a plain row.
fn idle(mut project: StoryProject) -> StoryProject {
    project.summary.clear();
    project.needs_you = 0;
    project.entries.clear();
    project
}

#[variant]
fn idle_projects() -> AnyView {
    let body = StoryBody::Projects {
        projects: vec![
            idle(quill()),
            idle(kestrel()),
            atlas(),
            idle(lumen()),
            other(),
        ],
    };
    view! { <DetailsScreenDemo body /> }.into_any()
}

#[variant]
fn agents_only() -> AnyView {
    view! {
        <DetailsScreenDemo body=StoryBody::Projects {
            projects: vec![lumen(), quill()],
        } />
    }
    .into_any()
}

#[variant]
fn items_only() -> AnyView {
    view! {
        <DetailsScreenDemo
            body=StoryBody::Projects {
                projects: vec![kestrel(), other()],
            }
            apps=vec![heron(2)]
        />
    }
    .into_any()
}

#[variant]
fn three_apps_fold_into_a_menu() -> AnyView {
    view! {
        <DetailsScreenDemo
            body=StoryBody::Projects {
                projects: vec![kestrel(), other()],
            }
            apps=vec![
                heron(2),
                story_app("kestrel", "Kestrel", 0),
                story_app("sketch", "Sketch", 1),
            ]
        />
    }
    .into_any()
}

#[variant]
fn loading() -> AnyView {
    view! {
        <DetailsScreenDemo body=StoryBody::Status(
            "Loading details…",
            StatusStateVariant::Loading,
        ) />
    }
    .into_any()
}

#[variant]
fn empty() -> AnyView {
    view! {
        <DetailsScreenDemo
            body=StoryBody::Status(
                "No agent is running, and no app has anything to show.",
                StatusStateVariant::Neutral,
            )
            apps=vec![heron(0)]
        />
    }
    .into_any()
}

#[variant]
fn unavailable() -> AnyView {
    view! {
        <DetailsScreenDemo body=StoryBody::Status(
            "This computer does not report agents or apps right now.",
            StatusStateVariant::Error,
        ) />
    }
    .into_any()
}

#[story(id = "details", name = "Home / project activity")]
const DETAILS: () = &[
    mixed,
    mixed_on_desktop,
    idle_projects,
    agents_only,
    items_only,
    three_apps_fold_into_a_menu,
    loading,
    empty,
    unavailable,
];
