//! Claude Code transcript -> wire events. See the R0 schema reference
//! (docs/planning/spikes/2026-06-05-r0-agent-structure-feasibility.md).

use std::collections::HashMap;

use serde_json::Value;

use crate::{
    adapter::{Adapter, basename, truncate},
    event::{Event, Hunk, HunkOp, InputOption, StepState},
};

/// Stateful: remembers the step label per `tool_use.id` so the matching
/// `tool_result` can re-emit the same step with a terminal state.
#[derive(Default)]
pub struct ClaudeAdapter {
    labels: HashMap<String, String>,
}

impl ClaudeAdapter {
    pub fn new() -> Self {
        Self::default()
    }

    fn map_user(&mut self, v: &Value, out: &mut Vec<Event>) {
        match v.pointer("/message/content") {
            Some(Value::String(s)) => {
                let id = str_at(v, "uuid");
                out.push(Event::Prompt {
                    id,
                    text: s.clone(),
                });
            }
            Some(Value::Array(items)) => {
                for item in items {
                    if item.get("type").and_then(Value::as_str) == Some("tool_result") {
                        let id = str_at(item, "tool_use_id");
                        let is_err = item
                            .get("is_error")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let text = self.labels.get(&id).cloned().unwrap_or_default();
                        out.push(Event::Step {
                            id,
                            text,
                            state: if is_err {
                                StepState::Warn
                            } else {
                                StepState::Done
                            },
                            detail: None,
                        });
                    }
                }
            }
            _ => {}
        }
    }

    fn map_assistant(&mut self, v: &Value, out: &mut Vec<Event>) {
        if let Some(content) = v.pointer("/message/content").and_then(Value::as_array) {
            for item in content {
                match item.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let t = item.get("text").and_then(Value::as_str).unwrap_or("");
                        if !t.is_empty() {
                            out.push(Event::Output {
                                text: t.to_string(),
                            });
                        }
                    }
                    Some("thinking") => {
                        out.push(Event::Status {
                            text: "thinking…".into(),
                            busy: true,
                        });
                    }
                    Some("tool_use") => self.map_tool_use(item, out),
                    _ => {}
                }
            }
        }
        if v.pointer("/message/stop_reason").and_then(Value::as_str) == Some("end_turn") {
            out.push(Event::TurnEnd {
                id: str_at(v, "uuid"),
            });
        }
    }

    fn map_tool_use(&mut self, item: &Value, out: &mut Vec<Event>) {
        let id = str_at(item, "id");
        let name = item.get("name").and_then(Value::as_str).unwrap_or("");
        let input = item.get("input").cloned().unwrap_or(Value::Null);
        match name {
            "AskUserQuestion" => {
                if let Some(q) = input.pointer("/questions/0") {
                    let options = q
                        .get("options")
                        .and_then(Value::as_array)
                        .map(|opts| {
                            opts.iter()
                                .map(|o| InputOption {
                                    label: str_at(o, "label"),
                                    description: str_at(o, "description"),
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    out.push(Event::InputRequest {
                        id,
                        header: str_at(q, "header"),
                        question: str_at(q, "question"),
                        options,
                        multi: q
                            .get("multiSelect")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    });
                }
            }
            "Edit" | "Write" => {
                let file = str_at(&input, "file_path");
                let label = format!("Edit {}", basename(&file));
                self.labels.insert(id.clone(), label.clone());
                out.push(Event::Step {
                    id: id.clone(),
                    text: label,
                    state: StepState::Running,
                    detail: None,
                });
                let (old, new) = if name == "Write" {
                    (
                        "",
                        input.get("content").and_then(Value::as_str).unwrap_or(""),
                    )
                } else {
                    (
                        input
                            .get("old_string")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                        input
                            .get("new_string")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                    )
                };
                let mut hunks = Vec::new();
                for l in old.lines() {
                    hunks.push(Hunk {
                        op: HunkOp::Del,
                        text: l.to_string(),
                    });
                }
                for l in new.lines() {
                    hunks.push(Hunk {
                        op: HunkOp::Add,
                        text: l.to_string(),
                    });
                }
                out.push(Event::Diff {
                    id: format!("{id}:diff"),
                    file,
                    hunks,
                });
            }
            "Bash" => {
                let label = match input.get("description").and_then(Value::as_str) {
                    Some(d) if !d.is_empty() => d.to_string(),
                    _ => {
                        let cmd = input.get("command").and_then(Value::as_str).unwrap_or("");
                        format!("Run `{}`", truncate(cmd, 60))
                    }
                };
                self.labels.insert(id.clone(), label.clone());
                out.push(Event::Step {
                    id,
                    text: label,
                    state: StepState::Running,
                    detail: None,
                });
            }
            other => {
                let label = other.to_string();
                self.labels.insert(id.clone(), label.clone());
                out.push(Event::Step {
                    id,
                    text: label,
                    state: StepState::Running,
                    detail: None,
                });
            }
        }
    }
}

impl Adapter for ClaudeAdapter {
    fn map(&mut self, line: &str) -> Vec<Event> {
        let v: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => return vec![],
        };
        let mut out = Vec::new();
        match v.get("type").and_then(Value::as_str) {
            Some("user") => self.map_user(&v, &mut out),
            Some("assistant") => self.map_assistant(&v, &mut out),
            _ => {}
        }
        out
    }
}

/// Read a string field, defaulting to "" when absent.
fn str_at(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Event, Hunk, HunkOp, InputOption, StepState};

    fn map_one(a: &mut ClaudeAdapter, line: &str) -> Vec<Event> {
        a.map(line)
    }

    #[test]
    fn user_string_content_is_a_prompt() {
        let mut a = ClaudeAdapter::new();
        let line =
            r#"{"type":"user","uuid":"u1","message":{"role":"user","content":"fix the bug"}}"#;
        assert_eq!(
            map_one(&mut a, line),
            vec![Event::Prompt {
                id: "u1".into(),
                text: "fix the bug".into()
            }]
        );
    }

    #[test]
    fn assistant_text_is_output_and_thinking_is_status() {
        let mut a = ClaudeAdapter::new();
        let line = r#"{"type":"assistant","uuid":"u2","message":{"stop_reason":"tool_use","content":[
            {"type":"thinking","thinking":"hmm"},
            {"type":"text","text":"Fixing it."}
        ]}}"#;
        assert_eq!(
            map_one(&mut a, line),
            vec![
                Event::Status {
                    text: "thinking…".into(),
                    busy: true
                },
                Event::Output {
                    text: "Fixing it.".into()
                },
            ]
        );
    }

    #[test]
    fn end_turn_emits_turn_end_after_content() {
        let mut a = ClaudeAdapter::new();
        let line = r#"{"type":"assistant","uuid":"u8","message":{"stop_reason":"end_turn","content":[
            {"type":"text","text":"Done."}
        ]}}"#;
        assert_eq!(
            map_one(&mut a, line),
            vec![
                Event::Output {
                    text: "Done.".into()
                },
                Event::TurnEnd { id: "u8".into() },
            ]
        );
    }

    #[test]
    fn empty_text_and_unknown_types_are_ignored() {
        let mut a = ClaudeAdapter::new();
        assert!(map_one(&mut a, r#"{"type":"system","subtype":"info"}"#).is_empty());
        assert!(map_one(&mut a, "not json").is_empty());
        let line =
            r#"{"type":"assistant","uuid":"u","message":{"content":[{"type":"text","text":""}]}}"#;
        assert!(map_one(&mut a, line).is_empty());
    }

    // Step (tool_use/tool_result) and diff coverage is added in later tasks.

    #[test]
    fn bash_tool_use_then_result_runs_then_done_with_same_label() {
        let mut a = ClaudeAdapter::new();
        let asst = r#"{"type":"assistant","uuid":"a1","message":{"stop_reason":"tool_use","content":[
            {"type":"tool_use","id":"t1","name":"Bash","input":{"command":"node x.js","description":"Run x"}}
        ]}}"#;
        assert_eq!(
            a.map(asst),
            vec![Event::Step {
                id: "t1".into(),
                text: "Run x".into(),
                state: StepState::Running,
                detail: None
            }]
        );
        let res = r#"{"type":"user","uuid":"r1","message":{"content":[
            {"type":"tool_result","tool_use_id":"t1","is_error":false,"content":"ok"}
        ]}}"#;
        assert_eq!(
            a.map(res),
            vec![Event::Step {
                id: "t1".into(),
                text: "Run x".into(),
                state: StepState::Done,
                detail: None
            }]
        );
    }

    #[test]
    fn errored_tool_result_is_warn() {
        let mut a = ClaudeAdapter::new();
        a.map(
            r#"{"type":"assistant","uuid":"a","message":{"content":[
            {"type":"tool_use","id":"t9","name":"Bash","input":{"command":"boom"}}
        ]}}"#,
        );
        let res = r#"{"type":"user","uuid":"r","message":{"content":[
            {"type":"tool_result","tool_use_id":"t9","is_error":true,"content":"err"}
        ]}}"#;
        assert_eq!(
            a.map(res),
            vec![Event::Step {
                id: "t9".into(),
                text: "Run `boom`".into(),
                state: StepState::Warn,
                detail: None
            }]
        );
    }

    #[test]
    fn edit_emits_step_then_diff_with_del_then_add_lines() {
        let mut a = ClaudeAdapter::new();
        let line = r#"{"type":"assistant","uuid":"a","message":{"content":[
            {"type":"tool_use","id":"e1","name":"Edit","input":{
                "file_path":"C:\\proj\\calc.js",
                "old_string":"  return a - b; // bug",
                "new_string":"  return a + b;",
                "replace_all":false
            }}
        ]}}"#;
        assert_eq!(
            a.map(line),
            vec![
                Event::Step {
                    id: "e1".into(),
                    text: "Edit calc.js".into(),
                    state: StepState::Running,
                    detail: None
                },
                Event::Diff {
                    id: "e1:diff".into(),
                    file: "C:\\proj\\calc.js".into(),
                    hunks: vec![
                        Hunk {
                            op: HunkOp::Del,
                            text: "  return a - b; // bug".into()
                        },
                        Hunk {
                            op: HunkOp::Add,
                            text: "  return a + b;".into()
                        },
                    ],
                },
            ]
        );
    }

    #[test]
    fn bash_without_description_falls_back_to_command() {
        let mut a = ClaudeAdapter::new();
        let out = a.map(
            r#"{"type":"assistant","uuid":"a","message":{"content":[
            {"type":"tool_use","id":"t","name":"Bash","input":{"command":"ls -la"}}
        ]}}"#,
        );
        assert_eq!(
            out,
            vec![Event::Step {
                id: "t".into(),
                text: "Run `ls -la`".into(),
                state: StepState::Running,
                detail: None
            }]
        );
    }

    /// Feed the whole R0 fixture turn and assert the full event sequence.
    #[test]
    fn golden_fixture_full_turn() {
        let raw = include_str!("../../tests/fixtures/claude/turn-bash-edit.ndjson");
        let mut a = ClaudeAdapter::new();
        let mut events = Vec::new();
        for line in raw.lines().filter(|l| !l.trim().is_empty()) {
            events.extend(a.map(line));
        }

        // 13 events across the 8-line turn (see the R0 decision note).
        assert_eq!(events.len(), 13, "got: {events:#?}");

        // Spot-check the shape rather than asserting every field verbatim.
        assert_eq!(events[0], Event::Prompt {
            id: "u1".into(),
            text: "Run `node -e \"console.log(require('./calc.js').add(2,2))\"` to see the bug, then fix calc.js so add returns a+b, and run it again.".into(),
        });
        assert_eq!(
            events[1],
            Event::Output {
                text: "Let me reproduce the bug first.".into()
            }
        );
        assert_eq!(
            events[2],
            Event::Step {
                id: "toolu_001".into(),
                text: "Run the buggy add".into(),
                state: StepState::Running,
                detail: None
            }
        );
        assert_eq!(
            events[3],
            Event::Step {
                id: "toolu_001".into(),
                text: "Run the buggy add".into(),
                state: StepState::Done,
                detail: None
            }
        );
        // The Edit produces a Step(Running) then a Diff:
        assert_eq!(
            events[6],
            Event::Step {
                id: "toolu_002".into(),
                text: "Edit calc.js".into(),
                state: StepState::Running,
                detail: None
            }
        );
        assert_eq!(
            events[7],
            Event::Diff {
                id: "toolu_002:diff".into(),
                file: "C:\\Users\\developer\\scratch\\r0-claude\\calc.js".into(),
                hunks: vec![
                    Hunk {
                        op: HunkOp::Del,
                        text: "  return a - b; // bug".into()
                    },
                    Hunk {
                        op: HunkOp::Add,
                        text: "  return a + b;".into()
                    },
                ],
            }
        );
        // Last event closes the turn.
        assert_eq!(events[12], Event::TurnEnd { id: "u8".into() });
    }

    #[test]
    fn askuserquestion_becomes_input_request() {
        let mut a = ClaudeAdapter::new();
        let line = r#"{"type":"assistant","uuid":"a","message":{"content":[
            {"type":"tool_use","id":"q1","name":"AskUserQuestion","input":{"questions":[
                {"header":"Indent","question":"Tabs or spaces?","multiSelect":false,"options":[
                    {"label":"Tabs","description":"hard tabs"},
                    {"label":"Spaces","description":"soft tabs"}
                ]}
            ]}}
        ]}}"#;
        assert_eq!(
            a.map(line),
            vec![Event::InputRequest {
                id: "q1".into(),
                header: "Indent".into(),
                question: "Tabs or spaces?".into(),
                options: vec![
                    InputOption {
                        label: "Tabs".into(),
                        description: "hard tabs".into()
                    },
                    InputOption {
                        label: "Spaces".into(),
                        description: "soft tabs".into()
                    },
                ],
                multi: false,
            }]
        );
    }
}
