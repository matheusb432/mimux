//! A project workspace's tasks sheet over its terminal and its section row, with invented
//! projects, sessions, and tasks.

use holt_book::{story, variant};
use leptos::prelude::*;
use mimux_models::apps::items::{AppIcon, AppIconFormat};
use pwf_models::task::{PriorityTier, TaskId};

use crate::{
    preview::ComponentPreview,
    shared::ui::{
        glass_sheet::{GlassSheet, GlassSheetBody, GlassSheetHeader},
        guided_tour::{GuidedTour, GuidedTourControl},
        lucide_icon::LucideIcon,
    },
    views::{
        apps::app_mark::AppMark,
        tasks::{
            task_lines::{TaskLines, TaskListHeading},
            task_list::{TaskLine, TaskList, TaskSummary},
        },
        terminal::ui::terminal_tabs::drawer_modes::{DrawerMode, DrawerModes},
    },
};

const WORKSPACE_FRAME_STYLE: &str = "position: fixed; inset: 0; display: flex; flex-direction: column; overflow: hidden; background: var(--bg);";
const TERMINAL_STYLE: &str = "flex: 1; min-height: 0; display: flex; flex-direction: column; justify-content: flex-end; padding: 0 0.25rem 0.5rem; font: 11px/19px var(--default-mono-font-family); color: #c8c8c0; white-space: pre-wrap;";
const TERMINAL_LINES: &[&str] = &[
    "## Context",
    "",
    "The harbor gauge reports drift after each tide table reload; see",
    "`gauge/src/drift.rs` (where readings settle) and `tables/src/load.rs`.",
    "",
    "## Done when",
    "",
    "Each reload keeps the calibrated offset unless the gauge changed.",
    "",
    "harbor on main",
    "> pwf session -w:g har41",
    "Confirm session dispatch",
    "Task        HAR-0041",
    "Title       Measure the tide gauge drift",
    "Agent       claude",
    "✓ Proceed with session dispatch? · yes",
    "running HAR-0041 inline...",
    "harbor on main took 9h12m",
    "> ",
];

fn mark(color: &str, glyph: &str) -> Option<AppIcon> {
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'><rect width='16' height='16' rx='4' fill='{color}'/><text x='8' y='12' font-size='10' text-anchor='middle' fill='#111' font-family='sans-serif'>{glyph}</text></svg>"
    );
    AppIcon::try_new(AppIconFormat::Svg, svg.into_bytes()).ok()
}

fn task(id: &str, title: &str) -> Option<TaskSummary> {
    Some(TaskSummary {
        id: TaskId::try_new(id).ok()?,
        title: title.to_owned(),
        priority: None,
        effort: None,
        running: false,
        waiting: false,
    })
}

fn task_list() -> Option<TaskList> {
    let mut running = task(
        "HAR-0041",
        "Measure the tide gauge drift against last spring's data",
    )?;
    running.running = true;
    running.priority = Some(PriorityTier::High);
    let mut waiting = task("HAR-0043", "Publish the corrected tide tables")?;
    waiting.waiting = true;
    let mut labels = task("HAR-0044", "Label the gauges along the north pier")?;
    labels.priority = Some(PriorityTier::Medium);
    let mut buoys = task("HAR-0038", "Log buoy positions with their mooring depth")?;
    buoys.running = true;
    let mut retry = task("HAR-0035", "Retry gauge uploads with a bounded backoff")?;
    retry.priority = Some(PriorityTier::Low);
    let line = |task, depth, dependent| TaskLine::Task {
        task,
        depth,
        dependent,
    };
    Some(TaskList {
        lines: vec![
            TaskLine::Group {
                name: "tides".to_owned(),
                members: 3,
                depth: 0,
            },
            line(running, 1, false),
            line(waiting, 2, true),
            line(labels, 1, false),
            line(buoys, 0, false),
            line(retry, 0, false),
            TaskLine::Group {
                name: "lamps".to_owned(),
                members: 2,
                depth: 0,
            },
            line(
                task("HAR-0029", "Repaint the pier lamps before the festival")?,
                1,
                false,
            ),
            line(
                task(
                    "HAR-0027",
                    "Name the lamp circuits after the posts they light",
                )?,
                1,
                false,
            ),
            line(
                task("HAR-0012", "Move the harbor log to the new ledger")?,
                0,
                false,
            ),
            line(
                task("HAR-0009", "Draw the depth chart in the unit the crew uses")?,
                0,
                false,
            ),
        ],
        hidden: 4,
    })
}

/// The section row with the shown section's guide at its end.
#[component]
fn SectionRow(apps: Vec<(&'static str, Option<AppIcon>)>) -> impl IntoView {
    let guide = GuidedTourControl::new(GuidedTour::new("story-workspace-sections", |_| Vec::new()));
    view! {
        <DrawerModes guide=Signal::stored(Some(guide)) on_guide=Callback::new(|()| {})>
            <DrawerMode label="Terminal" selected=true on_select=Callback::new(|()| {})>
                <LucideIcon icon=icondata::LuSquareTerminal size=17 />
            </DrawerMode>
            <DrawerMode label="Arquivos" selected=false on_select=Callback::new(|()| {})>
                <LucideIcon icon=icondata::LuFolder size=17 />
            </DrawerMode>
            {apps
                .into_iter()
                .map(|(name, icon)| {
                    view! {
                        <DrawerMode label=name selected=false on_select=Callback::new(|()| {})>
                            <AppMark icon=icon size=17 />
                        </DrawerMode>
                    }
                })
                .collect_view()}
        </DrawerModes>
    }
}

/// A floating control as the terminal places it, lit while `pressed`.
#[component]
fn Control(
    top: &'static str,
    icon: icondata::Icon,
    color: &'static str,
    pressed: bool,
) -> impl IntoView {
    view! {
        <div class="terminal-control-node" style=format!("right: 14px; top: {top};")>
            <div class="terminal-floating-control-surface" data-opacity="translucent">
                <button
                    type="button"
                    class="controls-control"
                    aria-pressed=pressed.then_some("true")
                    style=format!("color: {color}")
                >
                    <LucideIcon icon size=22 />
                </button>
            </div>
        </div>
    }
}

#[component]
fn Workspace(apps: Vec<(&'static str, Option<AppIcon>)>, sheet: Option<bool>) -> impl IntoView {
    let open = sheet.is_some();
    let expanded = sheet.unwrap_or(false);
    view! {
        <ComponentPreview>
            <div style=WORKSPACE_FRAME_STYLE>
                <div style="background: var(--bg2); padding-top: 0.25rem;">
                    <div style="display: flex; align-items: center; gap: 0.75rem; height: 2.75rem; padding: 0 0.75rem; font-weight: 600; color: var(--accent);">
                        <LucideIcon icon=icondata::LuHouse size=18 />
                        <span style="color: var(--dim)">"tides"</span>
                        <span>"harbor"</span>
                        <span style="color: var(--dim)">"lumen"</span>
                    </div>
                    <SectionRow apps />
                    <div style="height: 2.75rem; border-bottom: 1px solid var(--line); display: flex; align-items: center; padding: 0 0.75rem; gap: 1rem; color: var(--accent); font-size: 0.875rem; font-weight: 600;">
                        <LucideIcon icon=icondata::LuSquareTerminal size=16 />
                        "1"
                    </div>
                </div>
                <div style="position: relative; flex: 1; min-height: 0; display: flex;">
                    <div style=TERMINAL_STYLE>
                        {TERMINAL_LINES
                            .iter()
                            .map(|line| view! { <div>{*line}</div> })
                            .collect_view()}
                    </div>
                    <div class="terminal-controls-overlay">
                        {open.then(|| view! { <div class="terminal-controls-scrim"></div> })}
                        <Control
                            top="12rem"
                            icon=icondata::LuListTodo
                            color="#5ccfe6"
                            pressed=open
                        />
                        <Control
                            top="15.75rem"
                            icon=icondata::LuNotebookPen
                            color="#9b87f5"
                            pressed=false
                        />
                        <Control
                            top="19.5rem"
                            icon=icondata::LuShare
                            color="var(--accent)"
                            pressed=false
                        />
                    </div>
                </div>
                {open
                    .then(|| {
                        view! {
                            <GlassSheet
                                open=true
                                label="Tarefas"
                                on_close=Callback::new(|()| {})
                                expanded
                            >
                                <GlassSheetHeader
                                    close_label="Fechar"
                                    on_close=Callback::new(|()| {})
                                >
                                    <TaskListHeading open_count=Some(14) />
                                </GlassSheetHeader>
                                <GlassSheetBody>
                                    <TaskLines
                                        list=task_list().unwrap_or_default()
                                        select=Callback::new(|_| {})
                                    />
                                </GlassSheetBody>
                            </GlassSheet>
                        }
                    })}
            </div>
        </ComponentPreview>
    }
}

fn one_app() -> Vec<(&'static str, Option<AppIcon>)> {
    vec![("Heron", mark("#e0a03c", "P"))]
}

#[variant]
fn terminal_with_the_tasks_button() -> AnyView {
    view! { <Workspace apps=one_app() sheet=None /> }.into_any()
}

#[variant]
fn tasks_at_half_height() -> AnyView {
    view! { <Workspace apps=one_app() sheet=Some(false) /> }.into_any()
}

#[variant]
fn tasks_at_full_height() -> AnyView {
    view! { <Workspace apps=one_app() sheet=Some(true) /> }.into_any()
}

#[variant]
fn sections_with_two_apps() -> AnyView {
    view! {
        <Workspace
            apps=vec![("Heron", mark("#e0a03c", "P")), ("Métricas", mark("#7fe0c0", "M"))]
            sheet=None
        />
    }
    .into_any()
}

#[story(id = "workspace-tasks", name = "Workspace tasks and sections")]
const WORKSPACE_TASKS: () = &[
    terminal_with_the_tasks_button,
    tasks_at_half_height,
    tasks_at_full_height,
    sections_with_two_apps,
];
