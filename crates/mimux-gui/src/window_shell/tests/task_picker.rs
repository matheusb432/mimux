//! Which windows open the task picker, and its requests to the desktop.

use super::*;
use crate::window_shell::task_picker::{TaskPickerReply, TaskPickerRequest};

/// The task picker's requests the window sent the desktop since the last call.
fn task_picker_requests(window: &mut Window) -> Vec<TaskPickerRequest> {
    std::iter::from_fn(|| window.events.try_recv().ok())
        .filter_map(|event| match event {
            ShellEvent::TaskPicker(request) => Some(request),
            _ => None,
        })
        .collect()
}

#[test]
fn only_the_session_window_opens_the_task_picker_which_runs_commands_through_the_desktop() {
    let mut quake = window(None, WindowCapabilities::QUAKE);
    assert!(!quake.shell.toggle_task_picker());
    assert_eq!(quake.shell.task_picker_view(), None);
    assert_eq!(task_picker_requests(&mut quake), []);

    let mut window = window(None, WindowCapabilities::MAIN);
    window.update(&[], &["alpha"], &["alpha"]);
    assert!(window.shell.palette_shown());
    assert!(window.shell.toggle_task_picker());
    assert!(
        !window.shell.palette_shown(),
        "the palette gives way to the picker"
    );
    let fetch = match task_picker_requests(&mut window)[..] {
        [TaskPickerRequest::Fetch(fetch)] => Some(fetch),
        _ => None,
    }
    .unwrap();
    let task = TrackedTask {
        id: AgentTaskId::try_new("ZED-0001".to_owned()).unwrap(),
        title: TrackedTaskTitle::try_new("invented task".to_owned()).unwrap(),
        effort: None,
        priority: None,
        created_on: "2026-11-01".parse().unwrap(),
        blocked_by: Vec::new(),
        claim: None,
        group: None,
        body: TrackedTaskBody::from_text(String::new()),
    };
    let options = TaskSessionOptions {
        snippets: Vec::new(),
        agents: Vec::new(),
        efforts: Vec::new(),
        defaults: TaskSessionDefaults {
            agent: AgentChoice {
                harness: AgentHarness::ClaudeCode,
                account: None,
            },
            model: None,
            effort: TaskSessionEffort::High,
            model_efforts: Vec::new(),
            effort_fallback: TaskSessionEffort::High,
        },
    };
    window
        .shell
        .handle(ShellCommand::TaskPicker(TaskPickerReply::Fetched(
            TaskPickerFetched {
                id: fetch,
                tasks: Ok(TrackedTaskListing {
                    tasks: vec![task],
                    skipped_task_count: 0,
                }),
                options: Ok(options),
            },
        )));
    assert_eq!(
        window.shell.task_picker_view().unwrap().command_line,
        TaskPickerCommandLine::Ready("pwf session ZED-0001 -y".to_owned())
    );

    window
        .shell
        .task_picker_command(TaskPickerCommand::Dispatch(TaskPickerTab::Current));
    let dispatch = match &task_picker_requests(&mut window)[..] {
        [TaskPickerRequest::Dispatch(dispatch)] => Some(dispatch.clone()),
        _ => None,
    }
    .unwrap();
    assert_eq!(
        dispatch.target,
        TaskPickerTarget::CurrentSession(local("alpha"))
    );
    window
        .shell
        .handle(ShellCommand::TaskPicker(TaskPickerReply::Dispatched {
            id: dispatch.id,
            outcome: TaskPickerDispatchOutcome::Started,
        }));
    assert!(!window.shell.task_picker_shown());
    assert!(matches!(
        &task_picker_requests(&mut window)[..],
        [TaskPickerRequest::Save(_)]
    ));
}
