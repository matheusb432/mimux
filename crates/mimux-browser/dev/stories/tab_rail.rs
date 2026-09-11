use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    bottom_shelf::BottomShelf,
    button::{Button, ButtonSize, ButtonVariant},
    list_item_text::{ListItemText, ListItemTextPresentation},
    list_row::ListRow,
    lucide_icon::LucideIcon,
    preview::ComponentPreview,
    tab_rail::{
        TAB_RAIL_CONTROL_CLASS, TabRail, TabRailAction, TabRailActionTone, TabRailDismissButton,
        TabRailItem, TabRailItemTrigger, TabRailLabel,
    },
};

/// Orders the states so the most severe one wins when a tab summarizes several sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum SessionHealth {
    Connected,
    Attention,
    Connecting,
    Reconnecting,
    Failed,
}

impl SessionHealth {
    const ALL: [Self; 5] = [
        Self::Connected,
        Self::Connecting,
        Self::Reconnecting,
        Self::Failed,
        Self::Attention,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Connected => "Connected",
            Self::Attention => "New activity",
            Self::Connecting => "Connecting",
            Self::Reconnecting => "Reconnecting",
            Self::Failed => "Failed",
        }
    }

    const fn needs_notice(self) -> bool {
        matches!(self, Self::Failed | Self::Attention)
    }

    const fn outline_class(self) -> &'static str {
        match self {
            Self::Connected | Self::Attention => "hidden",
            Self::Connecting => "border-dashed border-faint motion-safe:animate-pulse",
            Self::Reconnecting => "border-dashed border-warning",
            Self::Failed => "border-solid border-danger",
        }
    }

    const fn segment_class(self) -> &'static str {
        match self {
            Self::Connected => "h-px bg-line",
            Self::Attention => "h-0.5 bg-text",
            Self::Connecting => "h-px bg-faint motion-safe:animate-pulse",
            Self::Reconnecting => "h-0.5 bg-warning",
            Self::Failed => "h-0.5 bg-danger",
        }
    }

    const fn chip_class(self) -> &'static str {
        match self {
            Self::Connected => "border-line text-dim",
            Self::Attention => "border-text/70 text-text",
            Self::Connecting => "border-dashed border-faint text-faint motion-safe:animate-pulse",
            Self::Reconnecting => "border-dashed border-warning text-warning",
            Self::Failed => "border-solid border-danger text-danger",
        }
    }

    const fn dot_class(self) -> &'static str {
        match self {
            Self::Connected => "bg-line",
            Self::Attention => "bg-text",
            Self::Connecting => "bg-faint motion-safe:animate-pulse",
            Self::Reconnecting => "bg-warning",
            Self::Failed => "bg-danger",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct DemoSession {
    name: &'static str,
    health: SessionHealth,
}

#[derive(Clone, PartialEq, Eq)]
struct DemoProject {
    name: &'static str,
    sessions: Vec<DemoSession>,
}

impl DemoProject {
    fn single(name: &'static str, health: SessionHealth) -> Self {
        Self {
            name,
            sessions: vec![DemoSession { name, health }],
        }
    }

    fn stacked(name: &'static str, sessions: [(&'static str, SessionHealth); 3]) -> Self {
        Self {
            name,
            sessions: sessions
                .into_iter()
                .map(|(name, health)| DemoSession { name, health })
                .collect(),
        }
    }
}

/// Selects how the active project tab exposes its stacked sessions.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SessionAffordance {
    None,
    TapToCycle,
    SegmentedUnderline,
    Sheet,
    InlineChips,
}

#[derive(Clone, Copy)]
struct RailDemo {
    projects: RwSignal<Vec<DemoProject>>,
    active_project: RwSignal<usize>,
    selected_session: RwSignal<usize>,
}

impl RailDemo {
    fn new(projects: Vec<DemoProject>) -> Self {
        Self {
            projects: RwSignal::new(projects),
            active_project: RwSignal::new(0),
            selected_session: RwSignal::new(0),
        }
    }

    fn project_count(self) -> usize {
        self.projects.with(Vec::len)
    }

    fn project_name_at(self, index: usize) -> &'static str {
        self.projects
            .with(|projects| projects.get(index).map_or("", |project| project.name))
    }

    fn sessions_at(self, index: usize) -> Vec<DemoSession> {
        self.projects.with(|projects| {
            projects
                .get(index)
                .map(|project| project.sessions.clone())
                .unwrap_or_default()
        })
    }

    fn session_count_at(self, index: usize) -> usize {
        self.projects.with(|projects| {
            projects
                .get(index)
                .map_or(0, |project| project.sessions.len())
        })
    }

    fn is_active(self, index: usize) -> bool {
        self.active_project.get() == index
    }

    fn project_health_at(self, index: usize) -> SessionHealth {
        let sessions = self.sessions_at(index);
        if self.is_active(index) {
            sessions
                .get(self.selected_session.get())
                .map_or(SessionHealth::Connected, |session| session.health)
        } else {
            sessions
                .iter()
                .map(|session| session.health)
                .max()
                .unwrap_or(SessionHealth::Connected)
        }
    }

    fn unviewed_notices(self) -> Vec<SessionHealth> {
        let active = self.active_project.get();
        let selected = self.selected_session.get();
        self.projects.with(|projects| {
            projects
                .iter()
                .enumerate()
                .flat_map(|(project_index, project)| {
                    project
                        .sessions
                        .iter()
                        .enumerate()
                        .map(move |(session_index, session)| {
                            (project_index, session_index, session.health)
                        })
                })
                .filter(|(project_index, session_index, health)| {
                    health.needs_notice()
                        && !(*project_index == active && *session_index == selected)
                })
                .map(|(_, _, health)| health)
                .collect()
        })
    }

    fn unviewed_sibling_notice_at(self, index: usize) -> Option<SessionHealth> {
        let viewed = self.is_active(index).then(|| self.selected_session.get());
        self.sessions_at(index)
            .into_iter()
            .enumerate()
            .filter(|(session_index, session)| {
                session.health.needs_notice() && viewed != Some(*session_index)
            })
            .map(|(_, session)| session.health)
            .max()
    }

    fn selected_session_name(self) -> String {
        self.sessions_at(self.active_project.get())
            .get(self.selected_session.get())
            .map_or_else(String::new, |session| session.name.to_owned())
    }

    fn selected_health(self) -> SessionHealth {
        self.project_health_at(self.active_project.get())
    }

    fn set_health(self, project_index: usize, session_index: usize, health: SessionHealth) {
        self.projects.update(|projects| {
            if let Some(session) = projects
                .get_mut(project_index)
                .and_then(|project| project.sessions.get_mut(session_index))
            {
                session.health = health;
            }
        });
    }

    fn set_selected_health(self, health: SessionHealth) {
        self.set_health(
            self.active_project.get_untracked(),
            self.selected_session.get_untracked(),
            health,
        );
    }

    fn clear_viewed_attention(self) {
        let project_index = self.active_project.get_untracked();
        let session_index = self.selected_session.get_untracked();
        let viewed = self
            .sessions_at(project_index)
            .get(session_index)
            .map(|session| session.health);
        if viewed == Some(SessionHealth::Attention) {
            self.set_health(project_index, session_index, SessionHealth::Connected);
        }
    }

    fn activate(self, index: usize) {
        self.active_project.set(index);
        self.selected_session.set(0);
        self.clear_viewed_attention();
    }

    fn select_session(self, index: usize) {
        self.selected_session.set(index);
        self.clear_viewed_attention();
    }

    fn cycle_session(self) {
        let count = self.session_count_at(self.active_project.get_untracked());
        if count < 2 {
            return;
        }
        let next = (self.selected_session.get_untracked() + 1) % count;
        self.select_session(next);
    }

    fn retry_session(self, project_index: usize, session_index: usize) {
        self.set_health(project_index, session_index, SessionHealth::Connecting);
    }

    fn close_project(self, index: usize) {
        self.projects.update(|projects| {
            if index < projects.len() {
                projects.remove(index);
            }
        });
        let remaining = self.project_count();
        let active = self.active_project.get_untracked();
        if remaining == 0 {
            self.active_project.set(0);
        } else if active >= remaining {
            self.active_project.set(remaining - 1);
        } else if active > index {
            self.active_project.set(active - 1);
        }
        self.selected_session.set(0);
    }
}

#[component]
fn SessionsAction(demo: RailDemo) -> impl IntoView {
    view! {
        <TabRailAction
            tone=TabRailActionTone::Accent
            aria_label="Return to sessions"
            on_click=Callback::new(move |()| demo.activate(0))
        >
            <LucideIcon icon=icondata::LuArrowLeft size=18 />
        </TabRailAction>
    }
}

#[component]
fn NoticeBadge(demo: RailDemo) -> impl IntoView {
    let notices = Memo::new(move |_| demo.unviewed_notices());
    let count = Memo::new(move |_| notices.with(Vec::len));
    let failing =
        Memo::new(move |_| notices.with(|notices| notices.contains(&SessionHealth::Failed)));

    view! {
        <span
            role="status"
            aria-label=move || format!("{} sessions need attention", count.get())
            class="absolute -right-2.5 -top-1.5 min-w-4 rounded-full px-1 text-center text-micro font-bold normal-case tracking-normal leading-4 text-bg"
            class:hidden=move || count.get() == 0
            class:bg-danger=move || failing.get()
            class:bg-text=move || !failing.get()
        >
            {move || count.get()}
        </span>
    }
}

#[component]
fn DemoTabBar(demo: RailDemo) -> impl IntoView {
    view! {
        <div class="flex border-t border-line bg-surface" aria-label="Preview application tabs">
            <button type="button" class="ui-tab-bar-button text-accent" aria-pressed="true">
                <span class="relative grid place-items-center">
                    <LucideIcon icon=icondata::LuSquareTerminal size=20 />
                    <NoticeBadge demo />
                </span>
                <span>"Terminal"</span>
            </button>
            <button type="button" class="ui-tab-bar-button text-dim" aria-pressed="false">
                <LucideIcon icon=icondata::LuFolder size=20 />
                <span>"Files"</span>
            </button>
        </div>
    }
}

#[component]
fn StatusOutline(#[prop(into)] health: Signal<SessionHealth>) -> impl IntoView {
    view! {
        <span
            aria-hidden="true"
            class=move || {
                format!(
                    "pointer-events-none absolute inset-x-1 inset-y-1.5 rounded-md border {}",
                    health.get().outline_class(),
                )
            }
        ></span>
    }
}

#[component]
fn AttentionDot(#[prop(into)] health: Signal<SessionHealth>) -> impl IntoView {
    view! {
        <span
            role="img"
            aria-label="New activity"
            class="h-1.5 w-1.5 flex-none rounded-full bg-accent"
            class:hidden=move || health.get() != SessionHealth::Attention
        ></span>
    }
}

#[component]
fn CountMark(demo: RailDemo, index: usize) -> impl IntoView {
    let count = Memo::new(move |_| demo.session_count_at(index));
    let active = Memo::new(move |_| demo.is_active(index));
    let sibling_notice = Memo::new(move |_| demo.unviewed_sibling_notice_at(index));
    let text = move || {
        if active.get() {
            format!("{}/{}", demo.selected_session.get() + 1, count.get())
        } else {
            count.get().to_string()
        }
    };
    let tone = move || match (active.get(), sibling_notice.get()) {
        (_, Some(SessionHealth::Failed)) => "bg-danger text-bg",
        (_, Some(_)) => "bg-text text-bg",
        (true, None) => "text-accent",
        (false, None) => "bg-surface2 text-faint",
    };

    view! {
        <span
            aria-hidden="true"
            class=move || {
                format!(
                    "flex-none rounded px-1 text-micro font-bold tabular-nums leading-4 {}",
                    tone(),
                )
            }
            class:hidden=move || count.get() < 2
        >
            {text}
        </span>
    }
}

#[component]
fn SessionSegments(demo: RailDemo, index: usize) -> impl IntoView {
    let active = Memo::new(move |_| demo.is_active(index));

    view! {
        <span
            aria-hidden="true"
            class="pointer-events-none absolute inset-x-1 bottom-0 flex h-0.5 items-end gap-0.5"
            class:hidden=move || !active.get()
        >
            {move || {
                demo.sessions_at(index)
                    .into_iter()
                    .enumerate()
                    .map(|(session_index, session)| {
                        let class = if demo.selected_session.get() == session_index {
                            "h-0.5 bg-accent"
                        } else {
                            session.health.segment_class()
                        };
                        view! { <span class=format!("flex-1 rounded-full {class}")></span> }
                    })
                    .collect_view()
            }}
        </span>
    }
}

#[component]
fn SessionChips(demo: RailDemo, index: usize) -> impl IntoView {
    let visible = Memo::new(move |_| demo.is_active(index) && demo.session_count_at(index) > 1);

    view! {
        <span class="flex flex-none items-center gap-1" class:hidden=move || !visible.get()>
            {move || {
                demo.sessions_at(index)
                    .into_iter()
                    .enumerate()
                    .map(|(session_index, session)| {
                        let selected = demo.selected_session.get() == session_index;
                        let class = if selected {
                            "border-accent bg-accent text-bg"
                        } else {
                            session.health.chip_class()
                        };
                        view! {
                            <button
                                type="button"
                                class=format!(
                                    "{TAB_RAIL_CONTROL_CLASS} grid h-6 min-w-6 place-items-center rounded-md border px-1 text-micro font-bold tabular-nums {class}",
                                )
                                aria-label=format!("{} - {}", session.name, session.health.label())
                                aria-pressed=selected.to_string()
                                on:click=move |_| demo.select_session(session_index)
                            >
                                {session_index + 1}
                            </button>
                        }
                    })
                    .collect_view()
            }}
        </span>
    }
}

#[component]
fn SessionSheet(demo: RailDemo, index: usize, open: RwSignal<bool>) -> impl IntoView {
    let project_name = demo.project_name_at(index);

    view! {
        <BottomShelf
            open
            title=Signal::derive(move || format!("{project_name} sessions"))
            close_label=Signal::derive(|| "Close session list".to_owned())
            on_dismiss=Callback::new(move |()| open.set(false))
        >
            {move || {
                view! {
                    <div class="flex flex-col pb-4">
                        {move || {
                            demo.sessions_at(index)
                                .into_iter()
                                .enumerate()
                                .map(|(session_index, session)| {
                                    let failed = session.health == SessionHealth::Failed;
                                    let detail = if failed {
                                        "Failed, tap to retry"
                                    } else {
                                        session.health.label()
                                    };
                                    view! {
                                        <ListRow
                                            aria_pressed=Signal::derive(move || {
                                                demo.selected_session.get() == session_index
                                            })
                                            on_click=Callback::new(move |()| {
                                                if failed {
                                                    demo.retry_session(index, session_index);
                                                }
                                                demo.select_session(session_index);
                                                open.set(false);
                                            })
                                        >
                                            <span
                                                aria-hidden="true"
                                                class=format!(
                                                    "h-2 w-2 flex-none rounded-full {}",
                                                    session.health.dot_class(),
                                                )
                                            ></span>
                                            <ListItemText presentation=ListItemTextPresentation::Truncated>
                                                <span>{session.name}</span>
                                                <span>{detail}</span>
                                            </ListItemText>
                                        </ListRow>
                                    }
                                })
                                .collect_view()
                        }}
                    </div>
                }
            }}
        </BottomShelf>
    }
}

#[component]
fn ProjectTab(demo: RailDemo, index: usize, affordance: SessionAffordance) -> impl IntoView {
    let name = demo.project_name_at(index);
    let is_active = Memo::new(move |_| demo.is_active(index));
    let health = Signal::derive(move || demo.project_health_at(index));
    let sheet_open = RwSignal::new(false);
    let item_active = Signal::derive(move || {
        is_active.get() && affordance != SessionAffordance::SegmentedUnderline
    });
    let fit_content = Signal::derive(move || {
        affordance == SessionAffordance::InlineChips
            && is_active.get()
            && demo.session_count_at(index) > 1
    });
    let aria_label = Signal::derive(move || format!("{name}, {}", health.get().label()));
    let on_click = Callback::new(move |()| {
        if !is_active.get_untracked() {
            demo.activate(index);
            return;
        }
        match affordance {
            SessionAffordance::TapToCycle | SessionAffordance::SegmentedUnderline => {
                demo.cycle_session();
            }
            SessionAffordance::Sheet => {
                if demo.session_count_at(index) > 1 {
                    sheet_open.set(true);
                }
            }
            SessionAffordance::None | SessionAffordance::InlineChips => {}
        }
    });

    view! {
        <TabRailItem
            active=item_active
            available=Signal::derive(|| true)
            fit_content
            data_name=name
        >
            <StatusOutline health />
            <TabRailItemTrigger
                active=is_active
                available=Signal::derive(|| true)
                aria_label
                on_click
            >
                <TabRailLabel>{name}</TabRailLabel>
                {(!matches!(
                    affordance,
                    SessionAffordance::InlineChips | SessionAffordance::SegmentedUnderline
                ))
                    .then(|| view! { <CountMark demo index /> })}
                <AttentionDot health />
            </TabRailItemTrigger>
            {(affordance == SessionAffordance::InlineChips)
                .then(|| view! { <SessionChips demo index /> })}
            {(affordance == SessionAffordance::SegmentedUnderline)
                .then(|| view! { <SessionSegments demo index /> })}
            <Show when=move || is_active.get()>
                <TabRailDismissButton
                    aria_label=format!("Close {name} tab")
                    on_click=Callback::new(move |()| demo.close_project(index))
                >
                    <LucideIcon icon=icondata::LuX size=15 />
                </TabRailDismissButton>
            </Show>
            {(affordance == SessionAffordance::Sheet)
                .then(|| view! { <SessionSheet demo index open=sheet_open /> })}
        </TabRailItem>
    }
}

#[component]
fn DemoRail(demo: RailDemo, affordance: SessionAffordance) -> impl IntoView {
    let project_count = demo.project_count();

    view! {
        <TabRail
            aria_label="Preview terminal tabs"
            start_el=move || view! { <SessionsAction demo /> }
        >
            {(0..project_count)
                .map(|index| view! { <ProjectTab demo index affordance /> })
                .collect_view()}
            <TabRailAction aria_label="Open another session" on_click=Callback::new(move |()| {})>
                <LucideIcon icon=icondata::LuPlus size=18 />
            </TabRailAction>
        </TabRail>
    }
}

#[component]
fn HealthControls(demo: RailDemo) -> impl IntoView {
    view! {
        <div class="flex flex-wrap justify-center gap-1.5">
            {SessionHealth::ALL
                .into_iter()
                .map(|health| {
                    view! {
                        <Button
                            size=ButtonSize::Compact
                            variant=ButtonVariant::Ghost
                            aria_pressed=Signal::derive(move || demo.selected_health() == health)
                            on_click=Callback::new(move |()| demo.set_selected_health(health))
                        >
                            {health.label()}
                        </Button>
                    }
                })
                .collect_view()}
        </div>
    }
}

#[component]
fn DemoCaption(
    demo: RailDemo,
    #[prop(into)] title: String,
    #[prop(into)] detail: String,
) -> impl IntoView {
    view! {
        <div class="flex min-h-52 flex-col items-center justify-center gap-3 px-4 text-center">
            <span class="text-sm font-semibold">{title}</span>
            <span class="text-xs text-dim">{detail}</span>
            <span class="font-mono text-xs text-accent" aria-live="polite">
                {move || {
                    format!("{} - {}", demo.selected_session_name(), demo.selected_health().label())
                }}
            </span>
            <span class="text-micro text-faint">"Set the viewed session's state:"</span>
            <HealthControls demo />
        </div>
    }
}

fn stacked_projects() -> Vec<DemoProject> {
    vec![
        DemoProject::stacked(
            "mux",
            [
                ("mux", SessionHealth::Connected),
                ("mux-1", SessionHealth::Failed),
                ("mux-2", SessionHealth::Attention),
            ],
        ),
        DemoProject::single("loom", SessionHealth::Connected),
        DemoProject::single("beacon", SessionHealth::Reconnecting),
    ]
}

fn rail_variant(
    demo: RailDemo,
    affordance: SessionAffordance,
    title: &'static str,
    detail: &'static str,
) -> AnyView {
    view! {
        <ComponentPreview>
            <div data-component-preview-fill>
                <DemoRail demo affordance />
                <DemoCaption demo title detail />
                <DemoTabBar demo />
            </div>
        </ComponentPreview>
    }
    .into_any()
}

fn stacked_variant(
    affordance: SessionAffordance,
    title: &'static str,
    detail: &'static str,
) -> AnyView {
    rail_variant(RailDemo::new(stacked_projects()), affordance, title, detail)
}

#[variant]
fn status_outlines() -> AnyView {
    let demo = RailDemo::new(vec![
        DemoProject::single("mux", SessionHealth::Connected),
        DemoProject::single("loom", SessionHealth::Connecting),
        DemoProject::single("beacon", SessionHealth::Reconnecting),
        DemoProject::single("comet", SessionHealth::Failed),
        DemoProject::single("delta", SessionHealth::Attention),
        DemoProject::single("ember", SessionHealth::Connected),
    ]);

    rail_variant(
        demo,
        SessionAffordance::None,
        "Outline carries connection state, a dot carries attention",
        "Dashed means in progress, solid red means failed, and attempt counts stay on the terminal surface. The Terminal item in the app tab bar counts every unviewed session that needs you.",
    )
}

#[variant]
fn stacked_tap_to_cycle() -> AnyView {
    stacked_variant(
        SessionAffordance::TapToCycle,
        "Tap the active tab again to step through its sessions",
        "The tab shows the project name and a position mark. Only the viewed session colors the outline; the mark turns white when a sibling has activity and red when one failed.",
    )
}

#[variant]
fn stacked_segmented_underline() -> AnyView {
    stacked_variant(
        SessionAffordance::SegmentedUnderline,
        "The underline splits into one segment per session",
        "The viewed session is the accent segment. Siblings sit as hairlines until they need you: white for activity, red for failed. Tap the active tab to step to the next session.",
    )
}

#[variant]
fn stacked_session_sheet() -> AnyView {
    stacked_variant(
        SessionAffordance::Sheet,
        "Tap the active tab to open its session sheet",
        "The sheet lists exact names and states, and a failed row retries on tap. The position mark carries the sibling cue until the sheet opens.",
    )
}

#[variant]
fn stacked_inline_chips() -> AnyView {
    stacked_variant(
        SessionAffordance::InlineChips,
        "Session chips live inside the active tab",
        "Each chip is a direct jump and wears its own outline. The tab grows to fit up to three chips and never adds a second row.",
    )
}

/// Proposed status outlines and four affordances for a project tab that stacks several sessions.
#[story(id = "tab-rail", name = "Tab Rail")]
const TAB_RAIL: () = &[
    status_outlines,
    stacked_tap_to_cycle,
    stacked_segmented_underline,
    stacked_session_sheet,
    stacked_inline_chips,
];
