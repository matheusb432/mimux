use pwf_models::{
    note::NoteId,
    project::ProjectId,
    revision::ContentRevision,
    task::{BlockedBy, EffortTier, PriorityTier, TaskId, TaskStatus, TaskTags, TaskTitle},
};

use crate::{
    app::App,
    browser::{ListTree, ListTreeBuilder, Project, ProjectScope, Record, RecordId, Snapshot},
    draft::TaskTarget,
};

pub(super) fn app() -> App {
    let mut app = App::new(ProjectScope::All);
    app.browser.replace(snapshot());
    app
}

pub(super) fn snapshot() -> Snapshot {
    let project = ProjectId::try_new("PWF").unwrap();
    let mut task = Record::new(
        RecordId::Task("pwf7".parse().unwrap()),
        project.clone(),
        "Build the picker".into(),
        "/tasks/PWF-0007.md".into(),
    );
    task.status = Some(TaskStatus::Active);
    task.set_body("## Goals\nSearch saved Markdown\n".into());
    let mut note = Record::new(
        RecordId::Note(NoteId::try_new("PWF-NOTE-0001").unwrap()),
        project.clone(),
        "Keyboard notes".into(),
        "/tasks/PWF-NOTE-0001.md".into(),
    );
    note.set_body("# Keyboard notes\nSearch saved Markdown and draft recovery".into());
    Snapshot {
        tasks_hidden: 0,
        scope: ProjectScope::All,
        projects: vec![Project {
            id: project,
            title: "pwf".into(),
            tasks_path: "/tasks".into(),
        }],
        records: vec![task, note],
        tree: ListTree::flat(2),
        warnings: Vec::new(),
    }
}

/// `release_prep` holds FOO-0012 and FOO-0013; FOO-0004 is blocked and folds under FOO-0003.
pub(super) fn folded_snapshot() -> Snapshot {
    let mut saved = snapshot();
    saved.records = ["FOO-0012", "FOO-0013", "FOO-0003", "FOO-0004", "FOO-0005"]
        .into_iter()
        .map(|raw| {
            let id: TaskId = raw.parse().unwrap();
            let mut record = Record::new(
                RecordId::Task(id.clone()),
                id.project_id().clone(),
                format!("{raw} title"),
                format!("/tasks/{raw}.md").into(),
            );
            record.status = Some(TaskStatus::Active);
            record.set_body(format!("{raw} body"));
            record
        })
        .collect();
    saved.records[3].blocked = true;
    saved.records[3].set_body("waits on the parser".into());
    let mut tree = ListTreeBuilder::default();
    let group = tree.open_group("release_prep".into(), 2);
    tree.push_record(0);
    tree.push_record(1);
    tree.close_group(group, 0);
    let blocker = tree.open_record(2, 1);
    tree.push_record(3);
    tree.close(blocker);
    tree.push_record(4);
    saved.tree = tree.finish();
    saved
}

pub(super) fn task_target() -> TaskTarget {
    TaskTarget {
        id: "pwf7".parse().unwrap(),
        revision: ContentRevision::try_new("a".repeat(64)).unwrap(),
        title: TaskTitle::try_new("Build the picker").unwrap(),
        tags: TaskTags::from_inputs(&["rust, tui".parse().unwrap()]),
        priority: Some(PriorityTier::High),
        effort: Some(EffortTier::Low),
        blocked_by: Some(BlockedBy::try_new(["aux2".parse().unwrap()]).unwrap()),
    }
}
