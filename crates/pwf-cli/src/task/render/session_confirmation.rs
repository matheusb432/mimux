use pwf_client::pb::{DispatchConfirmation, ResolvedAgent};
use pwf_models::session::SessionIdentity;

use super::session::{agent_name, effort_name};
use crate::render::{ConfirmationDefault, ConfirmationDialog, ConfirmationTone, Field};

const UNKNOWN_CREATED: &str = "(unknown)";
const SNIPPET_DESCRIPTION_CHARS_MAX: usize = 120;

pub(in crate::task) fn render_session_confirmation(
    confirmation: &DispatchConfirmation,
    resolved_agent: &ResolvedAgent,
    identity: &SessionIdentity,
) -> ConfirmationDialog {
    let is_compound = confirmation.task_ids.len() > 1;
    let mut details = vec![Field::new(
        if is_compound { "Tasks" } else { "Task" },
        identity,
    )];
    if !is_compound {
        details.extend([
            Field::new("Title", &confirmation.title),
            Field::new(
                "Created",
                confirmation.created.as_deref().unwrap_or(UNKNOWN_CREATED),
            ),
        ]);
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
    use pwf_client::pb::{Agent, SessionEffort};
    use pwf_models::session::SessionTaskIds;

    use super::*;

    fn identity(ids: &[&str]) -> SessionIdentity {
        SessionTaskIds::try_new(ids.iter().map(|id| id.parse().unwrap()))
            .unwrap()
            .identity()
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
            task_ids: vec!["FOO-0001".to_string()],
            title: "dispatch me".to_string(),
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
            &identity(&["FOO-0001"]),
        )
        .render(false, None);
        assert_eq!(
            out,
            "Confirm session dispatch\n\n  Task           FOO-0001\n  Title          dispatch me\n  Created        2026-07-01\n  Agent          codex\n  Model          custom-model\n  Effort         xhigh\n  Prompt prefix  yes"
        );
    }

    #[test]
    fn compound_confirmation_uses_the_sorted_session_identity() {
        let confirmation = DispatchConfirmation {
            task_ids: vec!["FOO-0023".to_string(), "FOO-0015".to_string()],
            title: "first supplied task".to_string(),
            created: Some("2026-07-01".to_string()),
            snippets: Vec::new(),
            has_pushed_prompt: false,
            worktree: None,
            resolved_agent: None,
        };

        let out = render_session_confirmation(
            &confirmation,
            &resolved_agent(Agent::Codex, None, None, SessionEffort::High),
            &identity(&["FOO-0023", "FOO-0015"]),
        )
        .render(false, None);

        assert!(out.contains("Tasks          foo15,foo23"), "{out}");
        assert!(out.contains("Model          agent configuration"), "{out}");
        assert!(!out.contains("first supplied task"), "{out}");
    }

    #[test]
    fn snippets_show_the_text_they_add_or_the_action_they_take() {
        let snippet = |id: &str, description: &str| pwf_client::pb::SessionSnippetSummary {
            id: id.to_string(),
            description: description.to_string(),
        };
        let confirmation = DispatchConfirmation {
            task_ids: vec!["FOO-0001".to_string()],
            title: "isolated work".to_string(),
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
            &identity(&["FOO-0001"]),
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
