//! Lists what `pwf session` accepts, so frontends can offer its choices without reading
//! `pwf/session.toml`.

use std::collections::BTreeMap;

use anyhow::Context as _;
use clap::Args;
use pwf_models::{
    session::{
        SessionEffort,
        options::{SessionOptions, SessionSnippetOption},
    },
    settings::SessionSettings,
};
use serde::Serialize;

use crate::{
    console::Console,
    render::{Field, render_fields},
    task::render::snippet_summary,
};

const WORKTREE_SNIPPET_SUMMARY: &str = "start the session in its Git worktree";

#[derive(Args, Debug)]
pub struct Arguments {
    /// Write the options as one JSON object
    #[arg(long)]
    json: bool,
}

pub(in crate::task) fn run(
    arguments: &Arguments,
    console: Console,
    settings: &SessionSettings,
) -> anyhow::Result<String> {
    let options = SessionOptions::new(settings.clone());
    let document = OptionsDocument::new(&options);
    if arguments.json {
        return serde_json::to_string_pretty(&document).context("serializing session options");
    }
    Ok(render(&document, console.color(), console.stdout_columns()))
}

/// The options as `--json` writes them.
#[derive(Debug, Serialize)]
struct OptionsDocument<'a> {
    snippets: Vec<SnippetOption<'a>>,
    agents: Vec<AgentOption<'a>>,
    efforts: [&'static str; SessionEffort::ALL.len()],
    defaults: SessionDefaults<'a>,
}

#[derive(Debug, Serialize)]
struct SnippetOption<'a> {
    id: &'a str,
    /// Absent for the built-in worktree snippet, which takes an action instead.
    text: Option<&'a str>,
}

#[derive(Debug, Serialize)]
struct AgentOption<'a> {
    id: &'static str,
    accounts: Vec<&'a str>,
}

/// What a session uses for each choice its command line leaves out.
#[derive(Debug, Serialize)]
struct SessionDefaults<'a> {
    agent: &'static str,
    account: Option<&'a str>,
    /// Applies only to `agent`; absent leaves the model to the agent's live configuration.
    model: Option<&'a str>,
    /// The effort for `model`.
    effort: &'static str,
    model_efforts: BTreeMap<&'a str, &'static str>,
    /// The effort for a model `model_efforts` does not name, including an absent model.
    effort_fallback: &'static str,
}

impl<'a> OptionsDocument<'a> {
    fn new(options: &'a SessionOptions) -> Self {
        let settings = options.settings();
        let model = settings.model();
        Self {
            snippets: options
                .snippets()
                .map(|snippet| SnippetOption {
                    id: snippet.id(),
                    text: match snippet {
                        SessionSnippetOption::Worktree => None,
                        SessionSnippetOption::Configured { text, .. } => Some(text.as_ref()),
                    },
                })
                .collect(),
            agents: options
                .agents()
                .map(|option| AgentOption {
                    id: option.agent.as_str(),
                    accounts: option.accounts.into_iter().map(AsRef::as_ref).collect(),
                })
                .collect(),
            efforts: SessionEffort::ALL.map(SessionEffort::as_str),
            defaults: SessionDefaults {
                agent: settings.agent().as_str(),
                account: settings.account().map(|account| account.name.as_ref()),
                model: model.map(AsRef::as_ref),
                effort: settings.effort_for_model(model).as_str(),
                model_efforts: settings
                    .model_efforts()
                    .iter()
                    .map(|(model, effort)| (model.as_ref(), effort.as_str()))
                    .collect(),
                effort_fallback: settings.effort().as_str(),
            },
        }
    }
}

fn render(options: &OptionsDocument<'_>, color: bool, columns: Option<usize>) -> String {
    let defaults = &options.defaults;
    let mut fields = vec![
        Field::new(
            "Default agent",
            defaults.account.map_or_else(
                || defaults.agent.to_string(),
                |account| format!("{}:{account}", defaults.agent),
            ),
        ),
        Field::new(
            "Default model",
            defaults.model.unwrap_or("agent configuration"),
        ),
        Field::new("Default effort", defaults.effort),
    ];
    if !defaults.model_efforts.is_empty() {
        let model_efforts = defaults
            .model_efforts
            .iter()
            .map(|(model, effort)| format!("{model} {effort}"))
            .collect::<Vec<_>>();
        fields.push(Field::new(
            "Model efforts",
            format!(
                "{}; otherwise {}",
                model_efforts.join(", "),
                defaults.effort_fallback
            ),
        ));
    }
    let agents = options
        .agents
        .iter()
        .map(|agent| {
            if agent.accounts.is_empty() {
                agent.id.to_string()
            } else {
                format!("{} (accounts: {})", agent.id, agent.accounts.join(", "))
            }
        })
        .collect::<Vec<_>>();
    fields.push(Field::new("Agents", agents.join(", ")));
    fields.push(Field::new("Efforts", options.efforts.join(", ")));
    for (index, snippet) in options.snippets.iter().enumerate() {
        fields.push(Field::new(
            if index == 0 { "Snippets" } else { "" },
            format!(
                "{}  {}",
                snippet.id,
                snippet
                    .text
                    .map_or_else(|| WORKTREE_SNIPPET_SUMMARY.to_string(), snippet_summary)
            ),
        ));
    }
    render_fields(&fields, color, columns)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use pwf_models::{
        session::{Agent, SessionEffort},
        settings::{AgentAccounts, SessionSettings},
    };

    use super::{OptionsDocument, SessionOptions, render};

    fn configured() -> SessionOptions {
        let accounts = AgentAccounts::new(
            BTreeMap::from([
                ("work".parse().unwrap(), "claude-work".parse().unwrap()),
                ("alt".parse().unwrap(), "claude-alt".parse().unwrap()),
            ]),
            BTreeMap::new(),
        );
        let account = accounts.get(Agent::Claude, &"alt".parse().unwrap());
        SessionOptions::new(
            SessionSettings::new(
                Agent::Claude,
                Some("opus".parse().unwrap()),
                SessionEffort::High,
            )
            .with_model_efforts(BTreeMap::from([
                ("opus".parse().unwrap(), SessionEffort::XHigh),
                ("fable".parse().unwrap(), SessionEffort::Medium),
            ]))
            .with_snippets(BTreeMap::from([
                ("sub".parse().unwrap(), "use subagents.".parse().unwrap()),
                ("g".parse().unwrap(), "grill me.".parse().unwrap()),
            ]))
            .with_accounts(accounts, account),
        )
    }

    #[test]
    fn options_list_the_worktree_snippet_first_and_resolve_a_bare_sessions_defaults() {
        let options = configured();

        assert_eq!(
            serde_json::to_value(OptionsDocument::new(&options)).unwrap(),
            serde_json::json!({
                "snippets": [
                    {"id": "w", "text": null},
                    {"id": "g", "text": "grill me."},
                    {"id": "sub", "text": "use subagents."},
                ],
                "agents": [
                    {"id": "claude", "accounts": ["alt", "work"]},
                    {"id": "codex", "accounts": []},
                ],
                "efforts": ["low", "medium", "high", "xhigh", "max"],
                "defaults": {
                    "agent": "claude",
                    "account": "alt",
                    "model": "opus",
                    "effort": "xhigh",
                    "model_efforts": {"fable": "medium", "opus": "xhigh"},
                    "effort_fallback": "high",
                },
            })
        );
    }

    #[test]
    fn missing_settings_default_to_codex_with_its_own_model() {
        let options = SessionOptions::new(SessionSettings::default());

        let options = serde_json::to_value(OptionsDocument::new(&options)).unwrap();

        assert_eq!(
            options["snippets"],
            serde_json::json!([{"id": "w", "text": null}])
        );
        assert_eq!(
            options["defaults"],
            serde_json::json!({
                "agent": "codex",
                "account": null,
                "model": null,
                "effort": "high",
                "model_efforts": {},
                "effort_fallback": "high",
            })
        );
    }

    #[test]
    fn text_lists_defaults_then_choices() {
        let options = configured();

        assert_eq!(
            render(&OptionsDocument::new(&options), false, None),
            [
                "  Default agent   claude:alt",
                "  Default model   opus",
                "  Default effort  xhigh",
                "  Model efforts   fable medium, opus xhigh; otherwise high",
                "  Agents          claude (accounts: alt, work), codex",
                "  Efforts         low, medium, high, xhigh, max",
                "  Snippets        w  start the session in its Git worktree",
                "                  g  grill me.",
                "                  sub  use subagents.",
            ]
            .join("\n")
        );
    }
}
