//! The session dispatcher's remembered choices, stored in
//! `<platform state directory>/pwf/session-dispatcher.toml`: the agent, model, effort, and
//! snippets of the last session it started, and the models and prompts recently started.
//!
//! The dispatcher rewrites this file each time it starts a session.

use std::{
    io::Write as _,
    path::{Path, PathBuf},
};

use pwf_models::session::{
    AgentModel, AgentSelection, PushedPrompt, SessionEffort, SessionSnippetId,
    options::SessionChoices,
};
use serde::{Deserialize, Serialize};

pub const MODEL_RECENTS_MAX: usize = 10;
pub const PROMPT_RECENTS_MAX: usize = 20;

/// The last started session's choices, its prompt left out, and the recent models and prompts,
/// most recent first, each once, and at most `MODEL_RECENTS_MAX` and `PROMPT_RECENTS_MAX`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionDispatcherState {
    last_dispatch: SessionChoices,
    model_recents: Vec<AgentModel>,
    prompt_recents: Vec<PushedPrompt>,
}

#[derive(Debug, thiserror::Error)]
pub enum SessionDispatcherStateError {
    #[error("cannot read the dispatcher's choices {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid dispatcher choices {}: {reason}", path.display())]
    Parse { path: PathBuf, reason: String },
    #[error("cannot write the dispatcher's choices {}", path.display())]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// The file's form; absent keys keep the defaults, and unknown keys from newer versions are
/// ignored.
#[derive(Debug, Default, Deserialize, Serialize)]
struct Document {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    effort: Option<String>,
    #[serde(default)]
    snippets: Vec<String>,
    #[serde(default)]
    model_recents: Vec<String>,
    #[serde(default)]
    prompt_recents: Vec<String>,
}

impl SessionDispatcherState {
    /// Returns `None` when the platform has no home directory.
    #[must_use]
    pub fn path() -> Option<PathBuf> {
        directories::BaseDirs::new().map(|directories| {
            directories
                .state_dir()
                .unwrap_or_else(|| directories.data_local_dir())
                .join("pwf/session-dispatcher.toml")
        })
    }

    /// The agent, model, effort, and snippets of the last started session.
    #[must_use]
    pub const fn last_dispatch(&self) -> &SessionChoices {
        &self.last_dispatch
    }

    #[must_use]
    pub fn model_recents(&self) -> &[AgentModel] {
        &self.model_recents
    }

    #[must_use]
    pub fn prompt_recents(&self) -> &[PushedPrompt] {
        &self.prompt_recents
    }

    /// Records a started session: its choices become the last ones, and its model and prompt
    /// the most recent.
    pub fn remember(&mut self, choices: &SessionChoices) {
        self.last_dispatch = SessionChoices {
            pushed_prompt: None,
            ..choices.clone()
        };
        if let Some(model) = &choices.model {
            remember_recent(&mut self.model_recents, model.clone(), MODEL_RECENTS_MAX);
        }
        if let Some(prompt) = &choices.pushed_prompt {
            remember_recent(&mut self.prompt_recents, prompt.clone(), PROMPT_RECENTS_MAX);
        }
    }

    /// A missing file selects the defaults.
    pub fn load_from(path: &Path) -> Result<Self, SessionDispatcherStateError> {
        let source = match std::fs::read_to_string(path) {
            Ok(source) => source,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(source) => {
                return Err(SessionDispatcherStateError::Read {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        let parse_error = |reason: String| SessionDispatcherStateError::Parse {
            path: path.to_path_buf(),
            reason,
        };
        let document: Document =
            toml::from_str(&source).map_err(|error| parse_error(error.to_string()))?;
        Self::try_from(document).map_err(parse_error)
    }

    /// Replaces the file atomically, creating its directory.
    pub fn store_to(&self, path: &Path) -> Result<(), SessionDispatcherStateError> {
        let write = || -> std::io::Result<()> {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let source = toml::to_string(&Document::from(self)).map_err(std::io::Error::other)?;
            let mut file = atomic_write_file::AtomicWriteFile::open(path)?;
            file.write_all(source.as_bytes())?;
            file.commit()
        };
        write().map_err(|source| SessionDispatcherStateError::Write {
            path: path.to_path_buf(),
            source,
        })
    }
}

impl From<&SessionDispatcherState> for Document {
    fn from(state: &SessionDispatcherState) -> Self {
        let choices = &state.last_dispatch;
        Self {
            agent: choices.agent.as_ref().map(ToString::to_string),
            model: choices.model.as_ref().map(ToString::to_string),
            effort: choices.effort.map(|effort| effort.as_str().to_string()),
            snippets: choices.snippets.iter().map(ToString::to_string).collect(),
            model_recents: state
                .model_recents
                .iter()
                .map(ToString::to_string)
                .collect(),
            prompt_recents: state
                .prompt_recents
                .iter()
                .map(ToString::to_string)
                .collect(),
        }
    }
}

impl TryFrom<Document> for SessionDispatcherState {
    type Error = String;

    fn try_from(document: Document) -> Result<Self, Self::Error> {
        fn parse<T: std::str::FromStr<Err: std::fmt::Display>>(
            key: &str,
            value: &str,
        ) -> Result<T, String> {
            value
                .parse()
                .map_err(|error| format!("{key} {value:?}: {error}"))
        }
        let mut state = Self {
            last_dispatch: SessionChoices {
                agent: document
                    .agent
                    .as_deref()
                    .map(|agent| parse::<AgentSelection>("agent", agent))
                    .transpose()?,
                model: document
                    .model
                    .as_deref()
                    .map(|model| parse::<AgentModel>("model", model))
                    .transpose()?,
                effort: document
                    .effort
                    .as_deref()
                    .map(|effort| parse::<SessionEffort>("effort", effort))
                    .transpose()?,
                snippets: document
                    .snippets
                    .iter()
                    .map(|id| parse::<SessionSnippetId>("snippet", id))
                    .collect::<Result<_, _>>()?,
                pushed_prompt: None,
            },
            model_recents: Vec::new(),
            prompt_recents: Vec::new(),
        };
        for model in document.model_recents.iter().rev() {
            let model = parse("model_recents", model)?;
            remember_recent(&mut state.model_recents, model, MODEL_RECENTS_MAX);
        }
        for prompt in document.prompt_recents.iter().rev() {
            let prompt = parse("prompt_recents", prompt)?;
            remember_recent(&mut state.prompt_recents, prompt, PROMPT_RECENTS_MAX);
        }
        Ok(state)
    }
}

/// Puts `value` first, dropping its earlier place and the oldest values past `max`.
fn remember_recent<T: PartialEq>(recents: &mut Vec<T>, value: T, max: usize) {
    recents.retain(|kept| *kept != value);
    recents.insert(0, value);
    recents.truncate(max);
}

#[cfg(test)]
mod tests {
    use pwf_models::session::{SessionEffort, options::SessionChoices};

    use super::{MODEL_RECENTS_MAX, SessionDispatcherState, SessionDispatcherStateError};

    fn dispatched(model: &str, prompt: &str) -> SessionChoices {
        SessionChoices {
            agent: Some("claude:alt".parse().unwrap()),
            model: Some(model.parse().unwrap()),
            effort: Some(SessionEffort::Max),
            snippets: vec!["w".parse().unwrap(), "g".parse().unwrap()],
            pushed_prompt: Some(prompt.parse().unwrap()),
        }
    }

    #[test]
    fn a_started_session_round_trips_as_the_last_choices_without_its_prompt() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("state/pwf/session-dispatcher.toml");
        assert_eq!(
            SessionDispatcherState::load_from(&path).unwrap(),
            SessionDispatcherState::default()
        );
        let mut state = SessionDispatcherState::default();
        state.remember(&dispatched("opus", "fix it first"));
        state.remember(&dispatched("fable", "review it"));
        state.remember(&dispatched("opus", "fix it first"));
        state.store_to(&path).unwrap();

        let loaded = SessionDispatcherState::load_from(&path).unwrap();

        assert_eq!(loaded, state);
        assert_eq!(
            loaded.last_dispatch(),
            &SessionChoices {
                pushed_prompt: None,
                ..dispatched("opus", "fix it first")
            }
        );
        assert_eq!(
            loaded
                .model_recents()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["opus", "fable"]
        );
        assert_eq!(
            loaded
                .prompt_recents()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["fix it first", "review it"]
        );
    }

    #[test]
    fn recents_keep_the_newest_values_and_an_invalid_file_is_refused() {
        let mut state = SessionDispatcherState::default();
        for number in 0..=MODEL_RECENTS_MAX {
            state.remember(&dispatched(&format!("model-{number}"), "go"));
        }
        assert_eq!(state.model_recents().len(), MODEL_RECENTS_MAX);
        assert_eq!(
            state.model_recents()[0].to_string(),
            format!("model-{MODEL_RECENTS_MAX}")
        );

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("session-dispatcher.toml");
        std::fs::write(&path, "effort = 'max'\nfuture_key = 1\n").unwrap();
        assert_eq!(
            SessionDispatcherState::load_from(&path)
                .unwrap()
                .last_dispatch()
                .effort,
            Some(SessionEffort::Max)
        );
        std::fs::write(&path, "effort = 'enormous'\n").unwrap();
        assert!(matches!(
            SessionDispatcherState::load_from(&path),
            Err(SessionDispatcherStateError::Parse { .. })
        ));
    }
}
