//! Whether the server detects the questions in its agents' final messages, as
//! `[agents.turn_questions]` in the user's `config.toml` says; detection is off without it.

use std::{
    io,
    path::{Path, PathBuf},
};

use mimux_models::ask::AskModel;
use thiserror::Error;

/// The model detection runs without a configured one: fast, and cheap on cached input.
pub const AGENT_TURN_QUESTIONS_MODEL_DEFAULT: &str = "claude-haiku-5-5";

/// Detection turned on, with the model `claude -p` runs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentTurnQuestionsConfig {
    pub model: AskModel,
}

#[derive(Debug, Error)]
pub enum AgentTurnQuestionsConfigError {
    #[error("reading `{}`", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("`{}` is not valid TOML: {detail}", path.display())]
    Syntax { path: PathBuf, detail: String },
    #[error("`agents.turn_questions` in `{}` {detail}", path.display())]
    Invalid { path: PathBuf, detail: String },
}

/// Reads the table; a missing file, table, or `enabled = false` turns detection off.
pub fn read(
    path: &Path,
) -> Result<Option<AgentTurnQuestionsConfig>, AgentTurnQuestionsConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(AgentTurnQuestionsConfigError::Read {
                path: path.to_owned(),
                source,
            });
        }
    };
    let document = text.parse::<toml_edit::DocumentMut>().map_err(|error| {
        AgentTurnQuestionsConfigError::Syntax {
            path: path.to_owned(),
            detail: error.to_string(),
        }
    })?;
    parse(&document).map_err(|detail| AgentTurnQuestionsConfigError::Invalid {
        path: path.to_owned(),
        detail,
    })
}

fn parse(document: &toml_edit::DocumentMut) -> Result<Option<AgentTurnQuestionsConfig>, String> {
    let Some(table) = document
        .get("agents")
        .and_then(|agents| agents.get("turn_questions"))
    else {
        return Ok(None);
    };
    let table = table
        .as_table_like()
        .ok_or_else(|| "must be a table".to_owned())?;
    for (key, _) in table.iter() {
        if !matches!(key, "enabled" | "model") {
            return Err(format!("has an unknown key `{key}`"));
        }
    }
    let enabled = match table.get("enabled") {
        None => false,
        Some(item) => item
            .as_bool()
            .ok_or_else(|| "`enabled` must be true or false".to_owned())?,
    };
    if !enabled {
        return Ok(None);
    }
    let model = match table.get("model") {
        None => AGENT_TURN_QUESTIONS_MODEL_DEFAULT.to_owned(),
        Some(item) => item
            .as_str()
            .ok_or_else(|| "`model` must be a string".to_owned())?
            .to_owned(),
    };
    let model = AskModel::try_new(model).map_err(|error| format!("`model`: {error}"))?;
    Ok(Some(AgentTurnQuestionsConfig { model }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> Result<Option<AgentTurnQuestionsConfig>, String> {
        parse(&text.parse().unwrap())
    }

    fn model(name: &str) -> AgentTurnQuestionsConfig {
        AgentTurnQuestionsConfig {
            model: AskModel::try_new(name.to_owned()).unwrap(),
        }
    }

    #[test]
    fn detection_is_off_unless_enabled() {
        assert_eq!(parsed(""), Ok(None));
        assert_eq!(parsed("[agents.turn_questions]\n"), Ok(None));
        assert_eq!(
            parsed("[agents.turn_questions]\nenabled = false\nmodel = \"x\"\n"),
            Ok(None)
        );
    }

    #[test]
    fn enabled_detection_runs_haiku_unless_a_model_is_named() {
        assert_eq!(
            parsed("[agents.turn_questions]\nenabled = true\n"),
            Ok(Some(model(AGENT_TURN_QUESTIONS_MODEL_DEFAULT)))
        );
        assert_eq!(
            parsed("[agents]\nturn_questions = { enabled = true, model = \"sonnet\" }\n"),
            Ok(Some(model("sonnet")))
        );
    }

    #[test]
    fn invalid_values_and_unknown_keys_are_refused() {
        for text in [
            "[agents]\nturn_questions = 1\n",
            "[agents.turn_questions]\nenabled = \"yes\"\n",
            "[agents.turn_questions]\nenabled = true\nmodel = \"two words\"\n",
            "[agents.turn_questions]\nenabled = true\nmodle = \"haiku\"\n",
        ] {
            assert!(parsed(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_missing_file_turns_detection_off() {
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(read(&directory.path().join("config.toml")).unwrap(), None);
    }
}
