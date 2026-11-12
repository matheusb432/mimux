//! The model the Ask window's conversations run: `ask.model` in Mimux's configuration, else
//! [`ASK_MODEL_DEFAULT`](mimux_models::ask::ASK_MODEL_DEFAULT).

use std::path::{Path, PathBuf};

use mimux_models::ask::AskModel;
use thiserror::Error;
use toml_edit::DocumentMut;

use super::{LocalServerError, read_configuration};

#[derive(Debug, Error)]
pub enum AskModelReadError {
    #[error(transparent)]
    Configuration(#[from] LocalServerError),
    #[error(
        "`ask.model` in `{}` must name a model as `claude --model` takes it, such as `{}`",
        configuration.display(),
        mimux_models::ask::ASK_MODEL_DEFAULT
    )]
    SettingInvalid { configuration: PathBuf },
}

/// Reads `ask.model` from the configuration at `configuration`. It reads a file, so call it where
/// blocking is allowed.
pub fn read_ask_model(configuration: &Path) -> Result<AskModel, AskModelReadError> {
    configured_ask_model(&read_configuration(configuration)?, configuration)
}

fn configured_ask_model(
    document: &DocumentMut,
    configuration: &Path,
) -> Result<AskModel, AskModelReadError> {
    let invalid = || AskModelReadError::SettingInvalid {
        configuration: configuration.to_owned(),
    };
    let Some(ask) = document.get("ask") else {
        return Ok(AskModel::default());
    };
    let Some(model) = ask.as_table_like().ok_or_else(invalid)?.get("model") else {
        return Ok(AskModel::default());
    };
    let model = model.as_str().ok_or_else(invalid)?;
    AskModel::try_new(model.to_owned()).map_err(|_| invalid())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_defaults_until_the_configuration_names_a_valid_one() {
        let path = Path::new("config.toml");
        let read = |contents: &str| configured_ask_model(&contents.parse().unwrap(), path);
        for absent in ["", "[server]\nport = 7000\n", "[ask]\n"] {
            assert_eq!(read(absent).unwrap(), AskModel::default(), "{absent:?}");
        }
        assert_eq!(read("[ask]\nmodel = 'opus'\n").unwrap().as_str(), "opus");
        for invalid in [
            "ask = 1\n",
            "[ask]\nmodel = 5\n",
            "[ask]\nmodel = ''\n",
            "[ask]\nmodel = 'two words'\n",
        ] {
            assert!(
                matches!(read(invalid), Err(AskModelReadError::SettingInvalid { .. })),
                "{invalid}"
            );
        }
    }
}
