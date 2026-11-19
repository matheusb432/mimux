//! Home's Branches section and a project's Tasks list with invented projects and tasks.

use gtl_models::projects::catalogue::ProjectId;
use holt_book::{story, variant};
use leptos::prelude::*;
use pwf_models::task::{PriorityTier, TaskId};

use super::connection_status::PHONE_FRAME_STYLE;
use crate::{
    preview::ComponentPreview,
    shared::ui::screen_body::{ScreenBody, ScreenBodyPresentation},
    views::{
        git::{
            branch_rows::{
                BranchHead, BranchMark, BranchRow, BranchRows, RemoteLabel, WorktreeLine,
            },
            branches_section::BranchesSection,
        },
        tasks::{
            task_lines::TaskLines,
            task_list::{TaskLine, TaskList, TaskSummary},
        },
    },
};

fn row(project: &str, name: &str, marks: Vec<BranchMark>, pushable: bool) -> Option<BranchRow> {
    Some(BranchRow {
        project: ProjectId::try_new(project).ok()?,
        name: name.to_owned(),
        head: BranchHead::Branch("main".to_owned()),
        marks,
        pushable,
        pushing: false,
        worktrees: Vec::new(),
    })
}

fn worktree(head: Option<&str>, ahead: u64, behind: u64, changes: Option<u64>) -> WorktreeLine {
    WorktreeLine {
        head: head.map_or(BranchHead::Detached, |name| {
            BranchHead::Branch(name.to_owned())
        }),
        comparison: "main".to_owned(),
        divergence: Some((ahead, behind)),
        changes: changes.map(BranchMark::Changes),
    }
}

fn diverged(remote: RemoteLabel, ahead: u64, behind: u64) -> BranchMark {
    BranchMark::Diverged {
        remote,
        ahead,
        behind,
    }
}

fn gus() -> RemoteLabel {
    RemoteLabel::OtherBox("gus".to_owned())
}

fn branch_rows() -> Option<BranchRows> {
    let atlas = row(
        "ATL",
        "atlas",
        vec![diverged(RemoteLabel::GitHub, 2, 5), diverged(gus(), 62, 0)],
        false,
    )?;
    let mut harbor = row(
        "HAR",
        "harbor",
        vec![BranchMark::Changes(1), diverged(RemoteLabel::GitHub, 23, 0)],
        true,
    )?;
    harbor.worktrees = vec![worktree(
        Some("worktree-agent-5d0c3e91a7f2b648"),
        1,
        908,
        None,
    )];
    let lumen = row(
        "LUM",
        "lumen",
        vec![diverged(RemoteLabel::GitHub, 1, 0), diverged(gus(), 1, 0)],
        true,
    )?;
    let mut tidewater = row("TID", "tidewater", Vec::new(), false)?;
    tidewater.head = BranchHead::Branch("feat/tide-table-export-retry".to_owned());
    tidewater.worktrees = vec![
        worktree(Some("feat/gauge-drift-report-footer"), 131, 0, None),
        worktree(Some("fix/pier-lamp-schedule"), 39, 0, Some(3)),
        worktree(Some("feat/harbor-sync-performance"), 110, 0, None),
    ];
    let mut beacon = row("BEA", "beacon", Vec::new(), false)?;
    beacon.worktrees = vec![worktree(Some("bea-0512"), 3, 586, None)];
    let mut quarry = row(
        "QUA",
        "quarry",
        vec![diverged(RemoteLabel::GitHub, 7, 0)],
        true,
    )?;
    quarry.pushing = true;
    quarry.worktrees = vec![worktree(None, 0, 253, Some(7))];
    let mut lantern = row(
        "LAN",
        "lantern",
        vec![
            BranchMark::Changes(12),
            BranchMark::NotOnRemote(RemoteLabel::GitHub),
        ],
        true,
    )?;
    lantern.head = BranchHead::Branch("dev/new-beam-rotation".to_owned());
    Some(BranchRows {
        rows: vec![atlas, harbor, lumen, tidewater, beacon, quarry, lantern],
        up_to_date: 13,
    })
}

#[component]
fn BranchesScreen(rows: BranchRows, push_all_busy: bool) -> impl IntoView {
    view! {
        <ComponentPreview>
            <div style=PHONE_FRAME_STYLE>
                <ScreenBody presentation=ScreenBodyPresentation::Picker>
                    <BranchesSection
                        rows=Signal::stored(rows)
                        push_all_busy=Signal::stored(push_all_busy)
                        on_push=Callback::new(|_| {})
                        on_push_all=Callback::new(|()| {})
                    />
                </ScreenBody>
            </div>
        </ComponentPreview>
    }
}

#[variant]
fn branches_needing_a_look() -> AnyView {
    view! { <BranchesScreen rows=branch_rows().unwrap_or_default() push_all_busy=false /> }
        .into_any()
}

#[variant]
fn push_all_under_way() -> AnyView {
    view! { <BranchesScreen rows=branch_rows().unwrap_or_default() push_all_busy=true /> }
        .into_any()
}

#[variant]
fn all_up_to_date() -> AnyView {
    view! {
        <BranchesScreen
            rows=BranchRows {
                rows: Vec::new(),
                up_to_date: 10,
            }
            push_all_busy=false
        />
    }
    .into_any()
}

#[story(id = "home-branches", name = "Home branches")]
const HOME_BRANCHES: () = &[branches_needing_a_look, push_all_under_way, all_up_to_date];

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
    Some(TaskList {
        lines: vec![
            TaskLine::Group {
                name: "tides".to_owned(),
                members: 3,
                depth: 0,
            },
            TaskLine::Task {
                task: running,
                depth: 1,
            },
            TaskLine::Task {
                task: waiting,
                depth: 2,
            },
            TaskLine::Task {
                task: task("HAR-0044", "Label the gauges")?,
                depth: 1,
            },
            TaskLine::Task {
                task: task("HAR-0012", "Repaint the pier lamps")?,
                depth: 0,
            },
        ],
        hidden: 6,
    })
}

#[variant]
fn grouped_tasks() -> AnyView {
    view! {
        <ComponentPreview>
            <div style=PHONE_FRAME_STYLE>
                <ScreenBody>
                    <TaskLines list=task_list().unwrap_or_default() select=Callback::new(|_| {}) />
                </ScreenBody>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[story(id = "project-tasks", name = "Project tasks")]
const PROJECT_TASKS: () = &[grouped_tasks];
