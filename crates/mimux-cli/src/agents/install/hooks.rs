//! The hooks that run `mimux agents report`, in a JSON file whose `hooks` member maps each event
//! to its hook groups, as Claude Code's `settings.json` and Codex's `hooks.json` do.

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::{
    ordered_object::{self, OrderedObject},
    registered::{ReportHarness, report_harness},
};

const HOOKS_MEMBER: &str = "hooks";
pub(super) const STATUS_LINE_REPORT_COMMAND: &str = "mimux agents report --status-line";

/// The events a harness runs `mimux agents report` for, which the agent status specification
/// maps to reports.
pub(super) struct ReportHooks {
    harness: ReportHarness,
    events: &'static [ReportedEvent],
}

struct ReportedEvent {
    name: &'static str,
    timeout_seconds: Option<u8>,
    runs_async: bool,
}

impl ReportedEvent {
    const fn claude(name: &'static str) -> Self {
        Self {
            name,
            timeout_seconds: None,
            runs_async: true,
        }
    }

    const fn codex(name: &'static str) -> Self {
        Self {
            name,
            timeout_seconds: Some(5),
            runs_async: true,
        }
    }
}

pub(super) const CLAUDE_CODE: ReportHooks = ReportHooks {
    harness: ReportHarness::ClaudeCode,
    events: &[
        ReportedEvent::claude("SessionStart"),
        ReportedEvent::claude("UserPromptSubmit"),
        ReportedEvent::claude("PreToolUse"),
        ReportedEvent::claude("PermissionRequest"),
        ReportedEvent::claude("PostToolUse"),
        ReportedEvent::claude("PostToolUseFailure"),
        ReportedEvent::claude("MessageDisplay"),
        ReportedEvent::claude("SubagentStart"),
        ReportedEvent::claude("SubagentStop"),
        ReportedEvent::claude("Notification"),
        ReportedEvent::claude("Stop"),
        ReportedEvent::claude("StopFailure"),
        ReportedEvent::claude("SessionEnd"),
    ],
};

/// Codex runs `SessionEnd` hooks synchronously whatever they ask, so the shorter timeouts bound
/// how long a report holds up an interrupt or an exit.
pub(super) const CODEX: ReportHooks = ReportHooks {
    harness: ReportHarness::Codex,
    events: &[
        ReportedEvent::codex("SessionStart"),
        ReportedEvent::codex("UserPromptSubmit"),
        ReportedEvent::codex("PreToolUse"),
        ReportedEvent::codex("PermissionRequest"),
        ReportedEvent::codex("PostToolUse"),
        ReportedEvent::codex("SubagentStart"),
        ReportedEvent::codex("SubagentStop"),
        ReportedEvent::codex("Stop"),
        ReportedEvent {
            name: "Interrupt",
            timeout_seconds: Some(3),
            runs_async: true,
        },
        ReportedEvent {
            name: "SessionEnd",
            timeout_seconds: Some(3),
            runs_async: false,
        },
    ],
};

/// A hooks file's new contents, when an edit changes it, and the events it added hooks to or
/// removed them from.
#[derive(Debug)]
pub(super) struct HooksEdit {
    pub(super) contents: Option<String>,
    pub(super) events: Vec<String>,
}

impl HooksEdit {
    fn unchanged() -> Self {
        Self {
            contents: None,
            events: Vec::new(),
        }
    }
}

/// Adds a report hook to every event of `hooks` that has no group reporting every call to
/// mimux, keeping the rest of `text` as written.
pub(super) fn install(
    text: Option<&str>,
    hooks: &ReportHooks,
) -> Result<HooksEdit, serde_json::Error> {
    let file = ordered_object::parse(text.unwrap_or("{}"))?;
    let mut events = match file.get(HOOKS_MEMBER) {
        Some(events) => ordered_object::parse(events.get())?,
        None => OrderedObject::default(),
    }
    .map(Member::Raw);
    let mut added = Vec::new();
    for event in hooks.events {
        let groups: Vec<Box<RawValue>> = match events.get(event.name) {
            Some(Member::Raw(groups)) => serde_json::from_str(groups.get())?,
            Some(Member::Edited(_)) | None => Vec::new(),
        };
        if groups
            .iter()
            .any(|group| reports_every_call(group, hooks.harness))
        {
            continue;
        }
        let mut groups: Vec<_> = groups.into_iter().map(Group::Raw).collect();
        groups.push(Group::Report(ReportGroup::new(hooks.harness, event)));
        events.insert(event.name, Member::Edited(groups));
        added.push(event.name.to_owned());
    }
    if added.is_empty() {
        return Ok(HooksEdit::unchanged());
    }
    let mut file = file.map(FileMember::Raw);
    file.insert(HOOKS_MEMBER, FileMember::Hooks(events));
    Ok(HooksEdit {
        contents: Some(ordered_object::render(&file)?),
        events: added,
    })
}

/// Removes every hook that reports `harness`'s events to mimux, matched or not, with the groups
/// and events left without hooks, keeping the rest of `text` as written.
pub(super) fn uninstall(
    text: Option<&str>,
    harness: ReportHarness,
) -> Result<HooksEdit, serde_json::Error> {
    let Some(text) = text else {
        return Ok(HooksEdit::unchanged());
    };
    let file = ordered_object::parse(text)?;
    let Some(events) = file.get(HOOKS_MEMBER) else {
        return Ok(HooksEdit::unchanged());
    };
    let mut removed = Vec::new();
    let mut failure = None;
    let events =
        ordered_object::parse(events.get())?.filter_map(|event, groups| {
            match prune_event(groups, harness) {
                Ok(Pruned::Unchanged(groups)) => Some(Member::Raw(groups)),
                Ok(Pruned::Edited(groups)) => {
                    removed.push(event.to_owned());
                    (!groups.is_empty()).then_some(Member::Edited(groups))
                }
                Err(error) => {
                    failure.get_or_insert(error);
                    None
                }
            }
        });
    if let Some(error) = failure {
        return Err(error);
    }
    if removed.is_empty() {
        return Ok(HooksEdit::unchanged());
    }
    let mut file = file.map(FileMember::Raw);
    file.insert(HOOKS_MEMBER, FileMember::Hooks(events));
    Ok(HooksEdit {
        contents: Some(ordered_object::render(&file)?),
        events: removed,
    })
}

/// Whether Claude Code settings' status line pipes its input to the report command, which only
/// its owner can arrange.
pub(super) fn status_line_reports(text: Option<&str>) -> bool {
    #[derive(Deserialize)]
    struct Settings {
        #[serde(rename = "statusLine")]
        status_line: Option<StatusLine>,
    }
    #[derive(Deserialize)]
    struct StatusLine {
        command: Option<String>,
    }
    text.and_then(|text| serde_json::from_str::<Settings>(text).ok())
        .and_then(|settings| settings.status_line?.command)
        .is_some_and(|command| command.contains(STATUS_LINE_REPORT_COMMAND))
}

enum Pruned {
    Unchanged(Box<RawValue>),
    Edited(Vec<Group>),
}

fn prune_event(
    groups_text: Box<RawValue>,
    harness: ReportHarness,
) -> Result<Pruned, serde_json::Error> {
    let groups: Vec<Box<RawValue>> = serde_json::from_str(groups_text.get())?;
    let mut edited = false;
    let mut kept = Vec::new();
    for group_text in groups {
        let Ok(group) = ordered_object::parse(group_text.get()) else {
            kept.push(Group::Raw(group_text));
            continue;
        };
        let Some(Ok(hooks)) = group
            .get(HOOKS_MEMBER)
            .map(|hooks| serde_json::from_str::<Vec<Box<RawValue>>>(hooks.get()))
        else {
            kept.push(Group::Raw(group_text));
            continue;
        };
        let count = hooks.len();
        let hooks: Vec<_> = hooks
            .into_iter()
            .filter(|hook| hook_harness(hook) != Some(harness))
            .collect();
        if hooks.len() == count {
            kept.push(Group::Raw(group_text));
            continue;
        }
        edited = true;
        if !hooks.is_empty() {
            let mut group = group.map(GroupMember::Raw);
            group.insert(HOOKS_MEMBER, GroupMember::Hooks(hooks));
            kept.push(Group::Pruned(group));
        }
    }
    Ok(if edited {
        Pruned::Edited(kept)
    } else {
        Pruned::Unchanged(groups_text)
    })
}

/// Whether a hook group runs the report command for every call: its matcher is absent or one of
/// the spellings that match every call, `""`, `"*"` or `".*"`.
fn reports_every_call(group: &RawValue, harness: ReportHarness) -> bool {
    #[derive(Deserialize)]
    struct HookGroup {
        matcher: Option<serde_json::Value>,
        #[serde(default)]
        hooks: Vec<Box<RawValue>>,
    }
    let Ok(group) = serde_json::from_str::<HookGroup>(group.get()) else {
        return false;
    };
    let unmatched = group
        .matcher
        .is_none_or(|matcher| matches!(matcher.as_str(), Some("" | "*" | ".*")));
    unmatched
        && group
            .hooks
            .iter()
            .any(|hook| hook_harness(hook) == Some(harness))
}

fn hook_harness(hook: &RawValue) -> Option<ReportHarness> {
    #[derive(Deserialize)]
    struct Hook {
        command: Option<String>,
    }
    serde_json::from_str::<Hook>(hook.get())
        .ok()?
        .command
        .and_then(|command| report_harness(&command))
}

#[derive(Serialize)]
#[serde(untagged)]
enum FileMember {
    Raw(Box<RawValue>),
    Hooks(OrderedObject<Member>),
}

/// An event's groups as written, or as this command rewrote them.
#[derive(Serialize)]
#[serde(untagged)]
enum Member {
    Raw(Box<RawValue>),
    Edited(Vec<Group>),
}

/// A hook group as written, the one `install` adds, or one `uninstall` took report hooks from.
#[derive(Serialize)]
#[serde(untagged)]
enum Group {
    Raw(Box<RawValue>),
    Report(ReportGroup),
    Pruned(OrderedObject<GroupMember>),
}

#[derive(Serialize)]
#[serde(untagged)]
enum GroupMember {
    Raw(Box<RawValue>),
    Hooks(Vec<Box<RawValue>>),
}

#[derive(Serialize)]
struct ReportGroup {
    hooks: [ReportHook; 1],
}

impl ReportGroup {
    const fn new(harness: ReportHarness, event: &ReportedEvent) -> Self {
        Self {
            hooks: [ReportHook {
                kind: "command",
                command: harness.command(),
                timeout_seconds: event.timeout_seconds,
                runs_async: event.runs_async,
            }],
        }
    }
}

#[derive(Serialize)]
struct ReportHook {
    #[serde(rename = "type")]
    kind: &'static str,
    command: &'static str,
    #[serde(rename = "timeout", skip_serializing_if = "Option::is_none")]
    timeout_seconds: Option<u8>,
    #[serde(rename = "async", skip_serializing_if = "std::ops::Not::not")]
    runs_async: bool,
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const CLAUDE_SETTINGS: &str = r#"{
  "model": "opus",
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "mimux agents report",
            "async": true
          }
        ]
      }
    ],
    "PreToolUse": [
      {
        "matcher": "Bash",
        "hooks": [{ "type": "command", "command": "guard" }]
      },
      {
        "matcher": "Read",
        "hooks": [{ "type": "command", "command": "mimux agents report", "async": true }]
      }
    ]
  },
  "statusLine": { "type": "command", "command": "cat | mimux agents report --status-line" },
  "env": { "B": "2", "A": "1" }
}
"#;

    fn json(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn installing_adds_the_missing_report_hooks_once_and_keeps_every_other_setting() {
        let edit = install(Some(CLAUDE_SETTINGS), &CLAUDE_CODE).unwrap();
        assert!(!edit.events.contains(&"Stop".to_owned()));
        assert!(edit.events.contains(&"PreToolUse".to_owned()));
        assert_eq!(edit.events.len(), CLAUDE_CODE.events.len() - 1);
        let written = edit.contents.unwrap();
        assert!(
            written.contains(r#""hooks": [{ "type": "command", "command": "guard" }]"#),
            "{written}"
        );
        let settings = json(&written);
        assert_eq!(
            settings["hooks"]["PreToolUse"][2],
            json!({"hooks": [{"type": "command", "command": "mimux agents report", "async": true}]})
        );
        let order = [
            "\"model\"",
            "\"hooks\"",
            "\"statusLine\"",
            "\"env\"",
            "\"B\"",
            "\"A\"",
        ]
        .map(|key| written.find(key).unwrap());
        assert!(order.is_sorted(), "{written}");

        let again = install(Some(&written), &CLAUDE_CODE).unwrap();
        assert!(again.contents.is_none() && again.events.is_empty());
    }

    #[test]
    fn codex_hooks_carry_its_timeouts_and_count_as_present_however_the_user_wired_them() {
        let edit = install(None, &CODEX).unwrap();
        assert_eq!(edit.events.len(), CODEX.events.len());
        let hooks = json(&edit.contents.unwrap());
        assert_eq!(
            hooks["hooks"]["Stop"][0]["hooks"][0],
            json!({"type": "command", "command": "mimux agents report --codex", "timeout": 5, "async": true})
        );
        assert_eq!(
            hooks["hooks"]["SessionEnd"][0]["hooks"][0],
            json!({"type": "command", "command": "mimux agents report --codex", "timeout": 3})
        );

        let wired_by_the_user: serde_json::Map<String, Value> = CODEX
            .events
            .iter()
            .zip([None, Some(""), Some("*"), Some(".*")].into_iter().cycle())
            .map(|(event, matcher)| {
                let mut report = json!({"hooks": [{
                    "type": "command",
                    "command": "\"$HOME/.local/bin/mimux\" agents report --codex 2>/dev/null || true"
                }]});
                if let Some(matcher) = matcher {
                    report["matcher"] = json!(matcher);
                }
                let groups = json!([
                    {"hooks": [{"type": "command", "command": "notify"}]},
                    report
                ]);
                (event.name.to_owned(), groups)
            })
            .collect();
        let wired_by_the_user = json!({"hooks": wired_by_the_user}).to_string();
        assert!(
            install(Some(&wired_by_the_user), &CODEX)
                .unwrap()
                .contents
                .is_none()
        );
        assert_eq!(
            install(Some(&wired_by_the_user), &CLAUDE_CODE)
                .unwrap()
                .events
                .len(),
            CLAUDE_CODE.events.len(),
            "Codex's reports do not report Claude Code's hooks"
        );
    }

    #[test]
    fn uninstalling_removes_only_report_hooks_and_the_groups_and_events_they_leave_empty() {
        let settings = r#"{
  "hooks": {
    "Stop": [
      { "hooks": [{ "type": "command", "command": "notify" }, { "type": "command", "command": "mimux agents report" }] }
    ],
    "PreToolUse": [
      { "matcher": "Bash", "hooks": [{ "type": "command", "command": "guard" }] },
      { "matcher": "Read", "hooks": [{ "type": "command", "command": "mimux agents report" }] }
    ],
    "SessionEnd": [{ "hooks": [{ "type": "command", "command": "mimux agents report --codex" }] }],
    "Notification": [{ "hooks": [{ "type": "command", "command": "/opt/bin/mimux agents report" }] }]
  },
  "model": "opus"
}
"#;
        let edit = uninstall(Some(settings), ReportHarness::ClaudeCode).unwrap();
        assert_eq!(edit.events, ["Stop", "PreToolUse", "Notification"]);
        let written = edit.contents.unwrap();
        assert!(
            written.contains(
                r#"{ "matcher": "Bash", "hooks": [{ "type": "command", "command": "guard" }] }"#
            ),
            "{written}"
        );
        let after = json(&written);
        assert_eq!(
            after,
            json!({
                "hooks": {
                    "Stop": [{"hooks": [{"type": "command", "command": "notify"}]}],
                    "PreToolUse": [
                        {"matcher": "Bash", "hooks": [{"type": "command", "command": "guard"}]}
                    ],
                    "SessionEnd": [
                        {"hooks": [{"type": "command", "command": "mimux agents report --codex"}]}
                    ]
                },
                "model": "opus"
            })
        );

        let again = uninstall(Some(&written), ReportHarness::ClaudeCode).unwrap();
        assert!(again.contents.is_none() && again.events.is_empty());
        assert!(
            uninstall(None, ReportHarness::Codex)
                .unwrap()
                .contents
                .is_none()
        );
    }

    #[test]
    fn a_file_that_is_not_an_object_of_hook_lists_is_refused() {
        for text in ["[]", r#"{"hooks": []}"#, r#"{"hooks": {"Stop": {}}}"#] {
            assert!(install(Some(text), &CLAUDE_CODE).is_err(), "{text}");
            assert!(
                uninstall(Some(text), ReportHarness::ClaudeCode).is_err(),
                "{text}"
            );
        }
    }

    #[test]
    fn only_a_status_line_that_pipes_to_the_report_command_reports() {
        assert!(status_line_reports(Some(CLAUDE_SETTINGS)));
        assert!(!status_line_reports(Some(
            r#"{"statusLine": {"type": "command", "command": "my-line"}}"#
        )));
        assert!(!status_line_reports(None));
    }
}
