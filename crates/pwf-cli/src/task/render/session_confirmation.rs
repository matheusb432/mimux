use pwf_client::pb::{DispatchConfirmation, ResolvedAgent};

use super::session::{agent_name, effort_name};
use crate::render::{ConfirmationDefault, ConfirmationDialog, ConfirmationTone, Field};

const UNKNOWN_CREATED: &str = "(unknown)";
const SNIPPET_DESCRIPTION_CHARS_MAX: usize = 120;

pub(in crate::task) fn render_session_confirmation(
    confirmation: &DispatchConfirmation,
    resolved_agent: &ResolvedAgent,
) -> ConfirmationDialog {
    let is_compound = confirmation.tasks.len() > 1;
    let id_width = confirmation
        .tasks
        .iter()
        .map(|task| task.id.chars().count())
        .max()
        .unwrap_or_default();
    let mut details = confirmation
        .tasks
        .iter()
        .enumerate()
        .map(|(index, task)| {
            let label = match index {
                0 if is_compound => "Tasks",
                0 => "Task",
                _ => "",
            };
            let row = format!("{:id_width$}  {}", task.id, task.title);
            Field::single_line(label, row.trim_end())
        })
        .collect::<Vec<_>>();
    if !is_compound {
        details.push(Field::new(
            "Created",
            confirmation.created.as_deref().unwrap_or(UNKNOWN_CREATED),
        ));
    }
    details.push(Field::new("Agent", agent_name(resolved_agent.agent)));
    if let Some(account) = &resolved_agent.account {
        details.push(Field::new("Account", account));
    }
    details.extend([
        Field::new(
            "Model",
            resolved_agent
                .model
                .as_deref()
                .unwrap_or("agent configuration"),
        ),
        Field::new("Effort", effort_name(resolved_agent.effort)),
        Field::new("Prompt prefix", yes_no(confirmation.has_pushed_prompt)),
    ]);
    for (index, snippet) in confirmation.snippets.iter().enumerate() {
        details.push(Field::new(
            if index == 0 { "Snippets" } else { "" },
            format!("{}  {}", snippet.id, snippet_summary(&snippet.description)),
        ));
    }
    ConfirmationDialog::new(
        "Confirm session dispatch",
        details,
        "Proceed with session dispatch?",
        ConfirmationDefault::Yes,
        ConfirmationTone::Informational,
    )
}

/// Collapses what a snippet adds or does to one line short enough to list beside its ID.
pub(in crate::task) fn snippet_summary(description: &str) -> String {
    truncated(description, SNIPPET_DESCRIPTION_CHARS_MAX)
}

fn truncated(text: &str, chars_max: usize) -> String {
    let mut characters = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((offset, _)) = characters.char_indices().nth(chars_max) {
        characters.truncate(offset);
        characters.push('…');
    }
    characters
}

fn yes_no(enabled: bool) -> &'static str {
    if enabled { "yes" } else { "no" }
}

#[cfg(test)]
mod tests {
    use pwf_client::pb::{Agent, SessionEffort, SessionTaskHeading};

    use super::*;

    fn task(id: &str, title: &str) -> SessionTaskHeading {
        SessionTaskHeading {
            id: id.to_string(),
            title: title.to_string(),
        }
    }

    fn resolved_agent(
        agent: Agent,
        account: Option<&str>,
        model: Option<&str>,
        effort: SessionEffort,
    ) -> ResolvedAgent {
        ResolvedAgent {
            agent: agent as i32,
            account: account.map(ToString::to_string),
            model: model.map(ToString::to_string),
            effort: effort as i32,
            program: String::new(),
        }
    }

    #[test]
    fn question_renders_dispatch_context_metadata_without_the_prompt_body() {
        let confirmation = DispatchConfirmation {
            tasks: vec![task("FOO-0001", "dispatch me")],
            created: Some("2026-07-01".to_string()),
            snippets: Vec::new(),
            has_pushed_prompt: true,
            worktree: None,
            resolved_agent: None,
        };
        let out = render_session_confirmation(
            &confirmation,
            &resolved_agent(
                Agent::Codex,
                None,
                Some("custom-model"),
                SessionEffort::Xhigh,
            ),
        )
        .render(false, None);
        assert_eq!(
            out,
            "Confirm session dispatch\n\n  Task           FOO-0001  dispatch me\n  Created        2026-07-01\n  Agent          codex\n  Model          custom-model\n  Effort         xhigh\n  Prompt prefix  yes"
        );
    }

    #[test]
    fn compound_confirmation_lists_each_task_with_its_title_in_session_order() {
        let confirmation = DispatchConfirmation {
            tasks: vec![
                task("FOO-0023", "marked first"),
                task("FOO-0015", "marked second"),
                task("BAR-0100", "a third"),
            ],
            created: Some("2026-07-01".to_string()),
            snippets: Vec::new(),
            has_pushed_prompt: false,
            worktree: None,
            resolved_agent: None,
        };

        let out = render_session_confirmation(
            &confirmation,
            &resolved_agent(Agent::Codex, None, None, SessionEffort::High),
        )
        .render(false, None);

        assert_eq!(
            out,
            "Confirm session dispatch\n\n  Tasks          FOO-0023  marked first\n                 FOO-0015  marked second\n                 BAR-0100  a third\n  Agent          codex\n  Model          agent configuration\n  Effort         high\n  Prompt prefix  no"
        );
    }

    #[test]
    fn task_rows_keep_one_line_each_cut_to_the_terminal_width() {
        let confirmation = DispatchConfirmation {
            tasks: vec![
                task("FOO-0001", &"long title ".repeat(10)),
                task("FOO-0002", "short"),
            ],
            ..DispatchConfirmation::default()
        };

        let out = render_session_confirmation(
            &confirmation,
            &resolved_agent(Agent::Claude, None, None, SessionEffort::High),
        )
        .render(false, Some(40));

        assert!(
            out.contains(
                "  Tasks          FOO-0001  long title l…\n                 FOO-0002  short\n"
            ),
            "{out}"
        );
    }

    #[test]
    fn snippets_show_the_text_they_add_or_the_action_they_take() {
        let snippet = |id: &str, description: &str| pwf_client::pb::SessionSnippetSummary {
            id: id.to_string(),
            description: description.to_string(),
        };
        let confirmation = DispatchConfirmation {
            tasks: vec![task("FOO-0001", "isolated work")],
            created: None,
            snippets: vec![
                snippet("g", "grill me."),
                snippet(
                    "w",
                    "start in /src/app.foo1 (branch foo1, new), then run `just test`",
                ),
                snippet("long", &format!("first line\n{}", "x".repeat(200))),
            ],
            has_pushed_prompt: true,
            worktree: None,
            resolved_agent: None,
        };

        let out = render_session_confirmation(
            &confirmation,
            &resolved_agent(
                Agent::Claude,
                Some("alt"),
                Some("opus"),
                SessionEffort::High,
            ),
        )
        .render(false, None);

        assert!(
            out.contains("Agent          claude\n  Account        alt\n"),
            "{out}"
        );
        assert!(
            out.ends_with(&format!(
                "Snippets       g  grill me.\n                 w  start in /src/app.foo1 \
                 (branch foo1, new), then run `just test`\n                 long  first line {}…",
                "x".repeat(109)
            )),
            "{out}"
        );
    }
}
