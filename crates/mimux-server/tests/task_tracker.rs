#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! Drives the task tracker's reads and adds through a real server with a stub `pwf`.

use std::path::{Path, PathBuf};

use mimux_models::{
    agents::AgentHarness,
    task_session::{TaskSessionEffort, TaskSessionOptions},
    task_tracker::{TrackedTask, TrackedTaskDraft, TrackedTaskListing, TrackedTaskTier},
};
use mimux_wire::pb::{self, task_tracker_service_client::TaskTrackerServiceClient};
use prost::Message as _;
use tonic::Code;

use crate::support;

const FIXTURE_RUNNER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../mimux-infra/tests/fixtures/tmux"
);

/// Prints `listing` or `options` beside it, or for `task add` appends its arguments to `adds`,
/// one per line and a blank line after them, and prints `draft` for a dry run or `added`
/// otherwise. Fails with the status in `exit` and the text in `stderr` while `exit` exists.
const PWF_FIXTURE: &str = r#"
root=$(dirname "$0")
if test -f "$root/exit"; then cat "$root/stderr" >&2; exit "$(cat "$root/exit")"; fi
case "$1 $2" in
  "task list") cat "$root/listing" ;;
  "task add")
    printf '%s\n' "$@" "" >> "$root/adds"
    case " $* " in
      *" --dry-run "*) cat "$root/draft" ;;
      *) cat "$root/added" ;;
    esac ;;
  "session-options "*) cat "$root/options" ;;
esac
"#;

/// Two active tasks, the second claimed and blocked by the first, then one whose effort pwf
/// does not grade.
const LISTING: &str = r#"[
  {"id": "ALP-0002", "project": "Alpha", "title": "draw the chart", "status": "active",
   "created": "2026-03-04", "effort": "low", "priority": null, "blocked_by": null,
   "claim": null, "body": "Goals"},
  {"id": "BET-0010", "project": "Beta", "title": "ship", "status": "active",
   "created": "2026-03-05", "effort": null, "priority": "highest", "blocked_by": ["ALP-0002"],
   "claim": {"agent": "codex", "box_name": "desk", "claimed_at": "2026-03-05T10:00:00Z"},
   "body": "Plan"},
  {"id": "BET-0011", "project": "Beta", "title": "later", "status": "active",
   "created": "2026-03-06", "effort": "colossal", "priority": null, "blocked_by": [],
   "claim": null, "body": ""}
]"#;

const OPTIONS: &str = r#"{
  "snippets": [{"id": "w", "text": null}, {"id": "g", "text": "Use git"}],
  "agents": [{"id": "claude", "accounts": ["alt"]}, {"id": "codex", "accounts": []}],
  "efforts": ["low", "medium", "high", "xhigh", "max"],
  "defaults": {"agent": "claude", "account": null, "model": "opus", "effort": "xhigh",
               "model_efforts": {}, "effort_fallback": "high"}
}"#;

/// The task pwf added, as `pwf task add --json` prints it.
const ADDED: &str = r#"{
  "id": "ALP-0003", "project": "Alpha", "title": "-e high: fix the chart", "status": "active",
  "created": "2026-03-07", "completed": null, "commits": null, "tags": null, "effort": null,
  "priority": null, "blocked_by": null, "group": null, "followup": null, "claim": null,
  "body": "- keep the axes", "created_groups": []
}"#;

/// The task pwf would add, as `pwf task add --dry-run --json` prints it.
const DRAFT: &str = r#"{
  "id": null, "project": "Alpha", "title": "-e high: fix the chart", "status": "active",
  "created": null, "completed": null, "commits": null, "tags": null, "effort": null,
  "priority": null, "blocked_by": null, "group": null, "followup": null, "claim": null,
  "body": "- keep the axes"
}"#;

/// Starts with `-`, which pwf would read as its effort flag were it not passed as text.
const SHORTHAND: &str = "-e high: fix the chart / keep the axes";

struct TrackerFixture {
    root: tempfile::TempDir,
    client: TaskTrackerServiceClient<support::Channel>,
    _server: support::ServerProcess,
}

impl TrackerFixture {
    fn bin(&self) -> PathBuf {
        self.root.path().join("bin")
    }

    /// Makes pwf fail with `code`, printing `reason` on stderr.
    fn fail(&self, code: i32, reason: &str) {
        std::fs::write(self.bin().join("stderr"), reason).unwrap();
        std::fs::write(self.bin().join("exit"), code.to_string()).unwrap();
    }

    /// The arguments of each `pwf task add` run, in order.
    fn adds(&self) -> Vec<Vec<String>> {
        let Ok(adds) = std::fs::read_to_string(self.bin().join("adds")) else {
            return Vec::new();
        };
        adds.split_terminator("\n\n")
            .map(|run| run.lines().map(str::to_owned).collect())
            .collect()
    }
}

/// A hermetic server whose `PATH` is `path`, or the stub pwf's directory before the inherited
/// one.
async fn fixture(path: Option<&Path>) -> TrackerFixture {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    std::os::unix::fs::symlink(FIXTURE_RUNNER, bin.join("pwf")).unwrap();
    std::fs::write(bin.join("pwf.fixture"), PWF_FIXTURE).unwrap();
    std::fs::write(bin.join("listing"), LISTING).unwrap();
    std::fs::write(bin.join("options"), OPTIONS).unwrap();
    std::fs::write(bin.join("added"), ADDED).unwrap();
    std::fs::write(bin.join("draft"), DRAFT).unwrap();
    support::migrate_data_home(&root.path().join(".run/dev-state/data"));
    let server = support::spawn_on_free_port(|port| {
        let mut command = support::server_command(root.path(), &[&bin]);
        command
            .args([
                "--hermetic",
                "--port",
                &port.to_string(),
                "--interface",
                "127.0.0.1",
            ])
            .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
            .stdout(std::process::Stdio::piped());
        if let Some(path) = path {
            command.env("PATH", path);
        }
        command.spawn().unwrap()
    });
    let client = TaskTrackerServiceClient::new(support::connect(server.port()).await);
    TrackerFixture {
        root,
        client,
        _server: server,
    }
}

fn reason(status: &tonic::Status) -> pb::ErrorReason {
    pb::ErrorDetail::decode(status.details()).unwrap().reason()
}

#[tokio::test]
async fn tasks_and_session_options_come_from_this_machines_pwf() {
    let mut fixture = fixture(None).await;

    let listing = TrackedTaskListing::try_from(
        fixture
            .client
            .list_tracked_tasks(pb::ListTrackedTasksRequest {})
            .await
            .unwrap()
            .into_inner(),
    )
    .unwrap();
    assert_eq!(listing.skipped_task_count, 1);
    assert_eq!(listing.tasks.len(), 2, "{listing:?}");
    let (first, second) = (&listing.tasks[0], &listing.tasks[1]);
    assert_eq!(
        (first.id.as_ref(), first.effort, first.body.as_str()),
        ("ALP-0002", Some(TrackedTaskTier::Low), "Goals")
    );
    assert_eq!(second.priority, Some(TrackedTaskTier::Highest));
    assert_eq!(second.blocked_by, std::slice::from_ref(&first.id));
    let claim = second.claim.as_ref().unwrap();
    assert_eq!(
        (
            claim.agent.as_ref(),
            claim.box_name.as_ref().map(AsRef::as_ref)
        ),
        ("codex", Some("desk"))
    );

    let options = TaskSessionOptions::try_from(
        fixture
            .client
            .get_task_session_options(pb::GetTaskSessionOptionsRequest {})
            .await
            .unwrap()
            .into_inner(),
    )
    .unwrap();
    let snippets = options
        .snippets
        .iter()
        .map(|snippet| snippet.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(snippets, ["w", "g"]);
    assert_eq!(options.agents[0].harness, AgentHarness::ClaudeCode);
    assert_eq!(options.defaults.agent.harness, AgentHarness::ClaudeCode);
    assert_eq!(options.defaults.effort, TaskSessionEffort::Xhigh);
    assert_eq!(options.efforts, TaskSessionEffort::ALL);
}

#[tokio::test]
async fn pwf_failures_answer_with_their_reasons() {
    let mut fixture = fixture(None).await;

    fixture.fail(69, "error: cannot connect to pwf-server");
    let unreachable = fixture
        .client
        .list_tracked_tasks(pb::ListTrackedTasksRequest {})
        .await
        .unwrap_err();
    assert_eq!(unreachable.code(), Code::Unavailable, "{unreachable:?}");
    assert_eq!(
        reason(&unreachable),
        pb::ErrorReason::TaskTrackerUnreachable
    );
    assert!(
        unreachable
            .message()
            .contains("cannot connect to pwf-server"),
        "{unreachable:?}"
    );

    fixture.fail(1, "error: invalid session.toml");
    let failed = fixture
        .client
        .get_task_session_options(pb::GetTaskSessionOptionsRequest {})
        .await
        .unwrap_err();
    assert_eq!(failed.code(), Code::FailedPrecondition, "{failed:?}");
    assert_eq!(reason(&failed), pb::ErrorReason::TaskTrackerFailed);
    assert!(
        failed.message().contains("invalid session.toml"),
        "{failed:?}"
    );

    std::fs::remove_file(fixture.bin().join("exit")).unwrap();
    std::fs::write(fixture.bin().join("listing"), "{}").unwrap();
    let unreadable = fixture
        .client
        .list_tracked_tasks(pb::ListTrackedTasksRequest {})
        .await
        .unwrap_err();
    assert_eq!(unreadable.code(), Code::DataLoss, "{unreadable:?}");
    assert_eq!(reason(&unreadable), pb::ErrorReason::TaskTrackerFailed);
}

fn add_request(request_id: &str) -> pb::AddTrackedTaskRequest {
    pb::AddTrackedTaskRequest {
        project_id: "ALP".to_owned(),
        shorthand: SHORTHAND.to_owned(),
        request_id: request_id.to_owned(),
    }
}

fn draft_request() -> pb::DraftTrackedTaskRequest {
    pb::DraftTrackedTaskRequest {
        project_id: "ALP".to_owned(),
        shorthand: SHORTHAND.to_owned(),
    }
}

#[tokio::test]
async fn adding_returns_the_task_and_every_retry_passes_its_request_id() {
    let mut fixture = fixture(None).await;

    for _attempt in 0..2 {
        let task = TrackedTask::try_from(
            fixture
                .client
                .add_tracked_task(add_request("picker-7"))
                .await
                .unwrap()
                .into_inner(),
        )
        .unwrap();
        assert_eq!(
            (task.id.as_ref(), task.title.as_ref(), task.body.as_str()),
            ("ALP-0003", "-e high: fix the chart", "- keep the axes")
        );
    }

    let add = [
        "task",
        "add",
        "--json",
        "--request-id=picker-7",
        "ALP",
        "--",
        SHORTHAND,
    ];
    assert_eq!(fixture.adds(), [add, add]);
}

#[tokio::test]
async fn drafting_renders_the_task_without_adding_it() {
    let mut fixture = fixture(None).await;

    let draft = TrackedTaskDraft::try_from(
        fixture
            .client
            .draft_tracked_task(draft_request())
            .await
            .unwrap()
            .into_inner(),
    )
    .unwrap();
    assert_eq!(
        (
            draft.title.as_ref(),
            draft.body.as_str(),
            draft.body.is_cut()
        ),
        ("-e high: fix the chart", "- keep the axes", false)
    );
    assert_eq!(
        fixture.adds(),
        [["task", "add", "--dry-run", "--json", "ALP", "--", SHORTHAND]]
    );
}

#[tokio::test]
async fn adding_and_drafting_failures_answer_with_their_reasons() {
    let mut fixture = fixture(None).await;

    let malformed = [
        fixture
            .client
            .add_tracked_task(pb::AddTrackedTaskRequest {
                shorthand: " ".to_owned(),
                ..add_request("picker-7")
            })
            .await
            .unwrap_err(),
        fixture
            .client
            .add_tracked_task(add_request("picker 7"))
            .await
            .unwrap_err(),
        fixture
            .client
            .draft_tracked_task(pb::DraftTrackedTaskRequest {
                project_id: "A".to_owned(),
                ..draft_request()
            })
            .await
            .unwrap_err(),
    ];
    for status in &malformed {
        assert_eq!(status.code(), Code::InvalidArgument, "{status:?}");
        assert_eq!(reason(status), pb::ErrorReason::InvalidArgument);
    }
    assert_eq!(fixture.adds(), Vec::<Vec<String>>::new());

    fixture.fail(
        2,
        "error: invalid value 'alp' for '<PROJECT>'\n\nUsage: pwf task add [OPTIONS] <PROJECT>\n",
    );
    let unknown_project = fixture
        .client
        .draft_tracked_task(draft_request())
        .await
        .unwrap_err();
    assert_eq!(
        unknown_project.code(),
        Code::FailedPrecondition,
        "{unknown_project:?}"
    );
    assert_eq!(reason(&unknown_project), pb::ErrorReason::TaskTrackerFailed);
    assert!(
        unknown_project
            .message()
            .ends_with("error: invalid value 'alp' for '<PROJECT>'"),
        "{unknown_project:?}"
    );

    fixture.fail(
        1,
        "error: task body shorthand must start with a nonempty title",
    );
    let untitled = fixture
        .client
        .add_tracked_task(add_request("picker-7"))
        .await
        .unwrap_err();
    assert_eq!(untitled.code(), Code::FailedPrecondition, "{untitled:?}");
    assert_eq!(reason(&untitled), pb::ErrorReason::TaskTrackerFailed);
    assert!(
        untitled
            .message()
            .contains("must start with a nonempty title"),
        "{untitled:?}"
    );

    fixture.fail(
        75,
        "error: pwf-server did not answer; the change may or may not have been applied.",
    );
    let unanswered = fixture
        .client
        .add_tracked_task(add_request("picker-7"))
        .await
        .unwrap_err();
    assert_eq!(unanswered.code(), Code::Unavailable, "{unanswered:?}");
    assert_eq!(reason(&unanswered), pb::ErrorReason::TaskTrackerUnreachable);

    fixture.fail(
        1,
        "error: Added task ALP-0003, but reading it back failed: pwf-server did not answer",
    );
    let unread = fixture
        .client
        .add_tracked_task(add_request("picker-7"))
        .await
        .unwrap_err();
    assert_eq!(
        unread.code(),
        Code::Unavailable,
        "pwf added the task, which a retry returns: {unread:?}"
    );
    assert_eq!(reason(&unread), pb::ErrorReason::TaskTrackerFailed);
    assert!(
        unread.message().contains("Added task ALP-0003"),
        "{unread:?}"
    );
}

#[tokio::test]
async fn a_machine_without_pwf_says_so() {
    let empty = tempfile::tempdir().unwrap();
    let mut fixture = fixture(Some(empty.path())).await;

    let missing = fixture
        .client
        .get_task_session_options(pb::GetTaskSessionOptionsRequest {})
        .await
        .unwrap_err();
    assert_eq!(missing.code(), Code::FailedPrecondition, "{missing:?}");
    assert_eq!(reason(&missing), pb::ErrorReason::TaskTrackerNotInstalled);
}
