//! The band's session choices: the agent, model, effort, snippets, and pushed prompt that Enter
//! dispatches with. They start as `pwf session` was given them.

use crossterm::event::{KeyCode, KeyEvent};
use pwf_models::session::{
    AgentModel, AgentSelection, PUSHED_PROMPT_CHAR_MAX, PushedPrompt, SessionEffort,
    SessionSnippetId,
    options::{ResolvedSessionChoices, SessionChoices, SessionOptions, SessionSnippetOption},
};
use ratatui_textarea::TextArea;

use crate::text_input;

const MODEL_BYTES_MAX: usize = 256;
/// One byte per character at most keeps any prompt the field holds within `PushedPrompt`'s bound.
const PROMPT_BYTES_MAX: usize = PUSHED_PROMPT_CHAR_MAX;

/// A choice typed into a field rather than cycled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TypedChoice {
    Model,
    Prompt,
}

/// The values ↑↓ walk in the model and prompt fields, most recent first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EarlierValues {
    pub models: Vec<AgentModel>,
    pub prompts: Vec<PushedPrompt>,
}

/// The earlier value a field shows, and the text typed before walking to it.
struct Walk {
    position: usize,
    typed: String,
}

pub(crate) struct Choices {
    options: SessionOptions,
    agent: Option<AgentSelection>,
    effort: Option<SessionEffort>,
    /// In the order the session appends them.
    snippets: Vec<SessionSnippetId>,
    model: TextArea<'static>,
    prompt: TextArea<'static>,
    /// The field taking typed keys, else the search.
    focus: Option<TypedChoice>,
    earlier: EarlierValues,
    walk: Option<Walk>,
}

impl Choices {
    /// The model field also walks the models the settings name after the earlier ones.
    pub(crate) fn new(
        options: SessionOptions,
        start: SessionChoices,
        mut earlier: EarlierValues,
    ) -> Self {
        let settings = options.settings();
        for model in settings
            .model()
            .into_iter()
            .chain(settings.model_efforts().keys())
        {
            if !earlier.models.contains(model) {
                earlier.models.push(model.clone());
            }
        }
        Self {
            agent: start.agent,
            effort: start.effort,
            snippets: start.snippets,
            model: field(start.model.as_ref().map(AsRef::as_ref)),
            prompt: field(start.pushed_prompt.as_ref().map(AsRef::as_ref)),
            options,
            focus: None,
            earlier,
            walk: None,
        }
    }

    pub(crate) const fn options(&self) -> &SessionOptions {
        &self.options
    }

    /// What Enter dispatches with; a blank model field, or `default`, leaves the model out.
    pub(crate) fn current(&self) -> SessionChoices {
        SessionChoices {
            agent: self.agent.clone(),
            model: self.text(TypedChoice::Model).parse().ok(),
            effort: self.effort,
            snippets: self.snippets.clone(),
            pushed_prompt: PushedPrompt::try_new(self.text(TypedChoice::Prompt)).ok(),
        }
    }

    pub(crate) fn resolved(&self) -> ResolvedSessionChoices {
        self.options.resolve(&self.current())
    }

    pub(crate) const fn focus(&self) -> Option<TypedChoice> {
        self.focus
    }

    pub(crate) fn text(&self, choice: TypedChoice) -> &str {
        self.input(choice)
            .lines()
            .first()
            .map_or("", String::as_str)
    }

    /// The field's text before its cursor, which the view places the terminal cursor after.
    pub(crate) fn text_before_cursor(&self, choice: TypedChoice) -> &str {
        let column = self.input(choice).cursor().1;
        let text = self.text(choice);
        text.char_indices()
            .nth(column)
            .map_or(text, |(offset, _)| &text[..offset])
    }

    /// Steps through the settings' default, then each agent alone and through each account.
    pub(crate) fn cycle_agent(&mut self, forward: bool) {
        let entries = std::iter::once(None)
            .chain(self.options.agent_selections().map(Some))
            .collect::<Vec<_>>();
        self.agent = cycle(&entries, &self.agent, forward);
    }

    /// Steps through the settings' default, then each effort.
    pub(crate) fn cycle_effort(&mut self, forward: bool) {
        let entries = std::iter::once(None)
            .chain(SessionEffort::ALL.map(Some))
            .collect::<Vec<_>>();
        self.effort = cycle(&entries, &self.effort, forward);
    }

    pub(crate) fn is_on(&self, snippet: SessionSnippetOption<'_>) -> bool {
        self.snippets
            .iter()
            .any(|chosen| chosen.as_ref() == snippet.id())
    }

    /// Turns the snippet at `position` among the offered ones on or off; one turned on joins the
    /// others in the offered order. Returns how many snippets are offered when none is there.
    pub(crate) fn toggle_snippet(&mut self, position: usize) -> Result<(), usize> {
        let offered = self.options.snippets().collect::<Vec<_>>();
        let Some((snippet, id)) = offered
            .get(position)
            .and_then(|snippet| Some((*snippet, snippet_id(*snippet)?)))
        else {
            return Err(offered.len());
        };
        if self.is_on(snippet) {
            self.snippets.retain(|chosen| *chosen != id);
            return Ok(());
        }
        let offered_position = |chosen: &SessionSnippetId| {
            offered
                .iter()
                .position(|snippet| snippet.id() == chosen.as_ref())
        };
        let before = self
            .snippets
            .iter()
            .position(|chosen| offered_position(chosen).is_none_or(|other| other > position))
            .unwrap_or(self.snippets.len());
        self.snippets.insert(before, id);
        Ok(())
    }

    /// Returns the snippets, agent, effort, and model to the settings' defaults.
    pub(crate) fn reset(&mut self) {
        self.agent = None;
        self.effort = None;
        self.snippets.clear();
        self.model = field(None);
        if self.focus == Some(TypedChoice::Model) {
            self.walk = None;
        }
    }

    pub(crate) fn start_typing(&mut self, choice: TypedChoice) {
        if self.focus != Some(choice) {
            self.focus = Some(choice);
            self.walk = None;
        }
    }

    pub(crate) fn stop_typing(&mut self) {
        self.focus = None;
        self.walk = None;
    }

    /// Edits the focused field: ↑ walks to an earlier value, ↓ back toward the typed text.
    /// Returns whether the field changed.
    pub(crate) fn type_key(&mut self, key: KeyEvent) -> bool {
        let Some(choice) = self.focus else {
            return false;
        };
        match key.code {
            KeyCode::Up => self.walk_earlier(choice, true),
            KeyCode::Down => self.walk_earlier(choice, false),
            _ => {
                let changed =
                    text_input::input_key(self.input_mut(choice), key, false, bytes_max(choice));
                if changed {
                    self.walk = None;
                }
                changed
            }
        }
    }

    pub(crate) fn paste(&mut self, text: &str) {
        if let Some(choice) = self.focus {
            text_input::paste(self.input_mut(choice), text, false, bytes_max(choice));
            self.walk = None;
        }
    }

    /// The flags of the command Enter runs, quoted for a shell, then `-y`, since Enter is the
    /// confirmation, or `--dry-run`.
    pub(crate) fn command_line_flags(&self, dry_run: bool) -> String {
        let choices = self.current();
        let mut words = Vec::new();
        if let Some(agent) = &choices.agent {
            words.extend(["-a".to_string(), agent.to_string()]);
        }
        if let Some(prompt) = &choices.pushed_prompt {
            words.extend(["-p".to_string(), prompt.to_string()]);
        }
        if !choices.snippets.is_empty() {
            let snippet_ids = choices
                .snippets
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>();
            words.push(format!("-w:{}", snippet_ids.join(",")));
        }
        if let Some(model) = &choices.model {
            words.extend(["-m".to_string(), model.to_string()]);
        }
        if let Some(effort) = choices.effort {
            words.extend(["-e".to_string(), effort.as_str().to_string()]);
        }
        words.push(if dry_run { "--dry-run" } else { "-y" }.to_string());
        words
            .iter()
            .map(|word| shell_words::quote(word))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn walk_earlier(&mut self, choice: TypedChoice, older: bool) -> bool {
        let values = match choice {
            TypedChoice::Model => self
                .earlier
                .models
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            TypedChoice::Prompt => self
                .earlier
                .prompts
                .iter()
                .map(ToString::to_string)
                .collect(),
        };
        let next = match (&self.walk, older) {
            (None, true) if !values.is_empty() => Some(0),
            (Some(walk), true) if walk.position + 1 < values.len() => Some(walk.position + 1),
            (Some(walk), false) if walk.position > 0 => Some(walk.position - 1),
            (Some(_), false) => None,
            _ => return false,
        };
        let typed = match self.walk.take() {
            Some(walk) => walk.typed,
            None => self.text(choice).to_string(),
        };
        let text = match next {
            Some(position) => {
                let text = values[position].clone();
                self.walk = Some(Walk { position, typed });
                text
            }
            None => typed,
        };
        *self.input_mut(choice) = field(Some(&text));
        true
    }

    fn input(&self, choice: TypedChoice) -> &TextArea<'static> {
        match choice {
            TypedChoice::Model => &self.model,
            TypedChoice::Prompt => &self.prompt,
        }
    }

    fn input_mut(&mut self, choice: TypedChoice) -> &mut TextArea<'static> {
        match choice {
            TypedChoice::Model => &mut self.model,
            TypedChoice::Prompt => &mut self.prompt,
        }
    }
}

/// Where the choices start: each one the command line gives, else the last started session's
/// while the settings still offer it. The prompt starts empty unless given.
pub(crate) fn starting_choices(
    options: &SessionOptions,
    given: SessionChoices,
    last: &SessionChoices,
) -> SessionChoices {
    let offered_agent =
        |agent: &AgentSelection| options.agent_selections().any(|offered| offered == *agent);
    let snippets = if given.snippets.is_empty() {
        last.snippets
            .iter()
            .filter(|id| {
                options
                    .snippets()
                    .any(|offered| offered.id() == id.as_ref())
            })
            .cloned()
            .collect()
    } else {
        given.snippets
    };
    SessionChoices {
        agent: given
            .agent
            .or_else(|| last.agent.clone().filter(offered_agent)),
        model: given.model.or_else(|| last.model.clone()),
        effort: given.effort.or(last.effort),
        snippets,
        pushed_prompt: given.pushed_prompt,
    }
}

const fn bytes_max(choice: TypedChoice) -> usize {
    match choice {
        TypedChoice::Model => MODEL_BYTES_MAX,
        TypedChoice::Prompt => PROMPT_BYTES_MAX,
    }
}

/// A one-line field holding `text`, its cursor at the end.
fn field(text: Option<&str>) -> TextArea<'static> {
    let mut input = TextArea::default();
    if let Some(text) = text {
        input.insert_str(text.replace(['\r', '\n'], " "));
    }
    input
}

fn snippet_id(snippet: SessionSnippetOption<'_>) -> Option<SessionSnippetId> {
    match snippet {
        SessionSnippetOption::Worktree => SessionSnippetId::WORKTREE.parse().ok(),
        SessionSnippetOption::Configured { id, .. } => Some(id.clone()),
    }
}

/// The entry after `current`, or before it, wrapping around; an unlisted `current` counts as the
/// first entry.
fn cycle<T: Clone + PartialEq>(entries: &[T], current: &T, forward: bool) -> T {
    let count = entries.len();
    let position = entries
        .iter()
        .position(|entry| entry == current)
        .unwrap_or(0);
    let next = if forward {
        (position + 1) % count
    } else {
        (position + count - 1) % count
    };
    entries[next].clone()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use pwf_models::{
        session::{
            Agent, SessionEffort,
            options::{SessionChoices, SessionOptions},
        },
        settings::{AgentAccounts, SessionSettings},
    };

    use super::{Choices, EarlierValues, TypedChoice, starting_choices};

    fn options() -> SessionOptions {
        let accounts = AgentAccounts::new(
            BTreeMap::from([("alt".parse().unwrap(), "claude-alt".parse().unwrap())]),
            BTreeMap::new(),
        );
        SessionOptions::new(
            SessionSettings::new(
                Agent::Claude,
                Some("opus".parse().unwrap()),
                SessionEffort::High,
            )
            .with_model_efforts(BTreeMap::from([(
                "fable".parse().unwrap(),
                SessionEffort::Medium,
            )]))
            .with_snippets(BTreeMap::from([
                ("g".parse().unwrap(), "grill me.".parse().unwrap()),
                ("sub".parse().unwrap(), "use subagents.".parse().unwrap()),
            ]))
            .with_accounts(accounts, None),
        )
    }

    fn choices(start: SessionChoices) -> Choices {
        Choices::new(options(), start, EarlierValues::default())
    }

    fn type_text(choices: &mut Choices, text: &str) {
        for character in text.chars() {
            choices.type_key(KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE));
        }
    }

    #[test]
    fn the_agent_cycles_from_the_default_through_each_agent_and_account_and_back() {
        let mut choices = choices(SessionChoices::default());
        let mut seen = Vec::new();
        for _ in 0..4 {
            choices.cycle_agent(true);
            seen.push(choices.current().agent.map(|agent| agent.to_string()));
        }
        assert_eq!(
            seen,
            [
                Some("claude".to_string()),
                Some("claude:alt".to_string()),
                Some("codex".to_string()),
                None
            ]
        );
        choices.cycle_agent(false);
        assert_eq!(
            choices.current().agent.map(|agent| agent.to_string()),
            Some("codex".to_string())
        );
        choices.cycle_effort(false);
        assert_eq!(choices.current().effort, Some(SessionEffort::Max));
        choices.cycle_effort(true);
        assert_eq!(choices.current().effort, None);
    }

    #[test]
    fn snippets_turned_on_join_in_the_offered_order_after_those_given_as_flags() {
        let mut choices = choices(SessionChoices {
            snippets: vec!["sub".parse().unwrap(), "g".parse().unwrap()],
            ..SessionChoices::default()
        });
        choices.toggle_snippet(1).unwrap();
        choices.toggle_snippet(0).unwrap();
        assert_eq!(choices.command_line_flags(false), "-w:w,sub -y");
        choices.toggle_snippet(1).unwrap();
        assert_eq!(choices.command_line_flags(false), "-w:w,g,sub -y");
        assert_eq!(choices.toggle_snippet(3), Err(3));
    }

    #[test]
    fn the_command_line_quotes_each_choice_and_ends_with_the_confirmation() {
        let mut choices = choices(SessionChoices {
            agent: Some("claude:alt".parse().unwrap()),
            effort: Some(SessionEffort::High),
            snippets: vec!["w".parse().unwrap()],
            pushed_prompt: Some("fix it first".parse().unwrap()),
            model: Some("opus".parse().unwrap()),
        });
        assert_eq!(
            choices.command_line_flags(false),
            "-a claude:alt -p 'fix it first' -w:w -m opus -e high -y"
        );
        choices.reset();
        assert_eq!(
            choices.command_line_flags(true),
            "-p 'fix it first' --dry-run"
        );
    }

    #[test]
    fn a_blank_or_default_model_leaves_the_settings_model_and_its_effort() {
        let mut choices = choices(SessionChoices::default());
        choices.start_typing(TypedChoice::Model);
        type_text(&mut choices, "default");
        assert_eq!(choices.current().model, None);
        assert_eq!(choices.resolved().model, Some("opus".parse().unwrap()));
        choices.reset();
        type_text(&mut choices, "fable");
        assert_eq!(choices.current().model, Some("fable".parse().unwrap()));
        assert_eq!(choices.resolved().effort, SessionEffort::Medium);
    }

    #[test]
    fn up_walks_earlier_values_and_down_returns_to_the_typed_text() {
        let mut choices = Choices::new(
            options(),
            SessionChoices::default(),
            EarlierValues {
                models: vec!["fable".parse().unwrap(), "sonnet".parse().unwrap()],
                prompts: Vec::new(),
            },
        );
        choices.start_typing(TypedChoice::Model);
        type_text(&mut choices, "so");
        let up = KeyEvent::new(KeyCode::Up, KeyModifiers::NONE);
        let down = KeyEvent::new(KeyCode::Down, KeyModifiers::NONE);
        let mut walked = Vec::new();
        for key in [up, up, up, up, down, down, down] {
            choices.type_key(key);
            walked.push(choices.text(TypedChoice::Model).to_string());
        }
        assert_eq!(
            walked,
            ["fable", "sonnet", "opus", "opus", "sonnet", "fable", "so"]
        );
        choices.start_typing(TypedChoice::Prompt);
        assert!(!choices.type_key(up));
    }

    #[test]
    fn choices_start_as_given_else_as_last_started_while_still_offered() {
        let options = options();
        let last = SessionChoices {
            agent: Some("claude:gone".parse().unwrap()),
            model: Some("fable".parse().unwrap()),
            effort: Some(SessionEffort::Max),
            snippets: vec!["gone".parse().unwrap(), "sub".parse().unwrap()],
            pushed_prompt: None,
        };

        let started = starting_choices(&options, SessionChoices::default(), &last);
        let given = starting_choices(
            &options,
            SessionChoices {
                agent: Some("codex".parse().unwrap()),
                effort: Some(SessionEffort::Low),
                snippets: vec!["w".parse().unwrap()],
                pushed_prompt: Some("fix it".parse().unwrap()),
                model: None,
            },
            &SessionChoices {
                agent: Some("claude:alt".parse().unwrap()),
                ..last.clone()
            },
        );

        assert_eq!(
            started,
            SessionChoices {
                agent: None,
                model: Some("fable".parse().unwrap()),
                effort: Some(SessionEffort::Max),
                snippets: vec!["sub".parse().unwrap()],
                pushed_prompt: None,
            }
        );
        assert_eq!(
            given,
            SessionChoices {
                agent: Some("codex".parse().unwrap()),
                model: Some("fable".parse().unwrap()),
                effort: Some(SessionEffort::Low),
                snippets: vec!["w".parse().unwrap()],
                pushed_prompt: Some("fix it".parse().unwrap()),
            }
        );
    }
}
