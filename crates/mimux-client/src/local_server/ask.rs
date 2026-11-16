//! The Ask window's settings: `ask.launcher` and `ask.model` in Mimux's configuration, else
//! [`ASK_LAUNCHER_DEFAULT`](mimux_models::ask::ASK_LAUNCHER_DEFAULT) and
//! [`ASK_MODEL_DEFAULT`](mimux_models::ask::ASK_MODEL_DEFAULT).

use std::path::{Path, PathBuf};

use mimux_models::ask::{AskLauncher, AskModel, AskSettings};
use thiserror::Error;
use toml_edit::{DocumentMut, Item, Table, TableLike};

use super::{LocalServerError, read_configuration};

const ASK_TABLE: &str = "ask";
const ASK_LAUNCHER_KEY: &str = "launcher";
const ASK_MODEL_KEY: &str = "model";

#[derive(Debug, Error)]
pub enum AskSettingsReadError {
    #[error(transparent)]
    Configuration(#[from] LocalServerError),
    #[error("`ask` in `{}` must be a table", configuration.display())]
    TableInvalid { configuration: PathBuf },
    #[error(
        "`ask.launcher` in `{}` must name a program that starts Claude Code, such as `{}`",
        configuration.display(),
        mimux_models::ask::ASK_LAUNCHER_DEFAULT
    )]
    LauncherInvalid { configuration: PathBuf },
    #[error(
        "`ask.model` in `{}` must name a model as `claude --model` takes it, such as `{}`",
        configuration.display(),
        mimux_models::ask::ASK_MODEL_DEFAULT
    )]
    ModelInvalid { configuration: PathBuf },
}

/// Reads `ask.launcher` and `ask.model` from the configuration at `configuration`. It reads a
/// file, so call it where blocking is allowed.
pub fn read_ask_settings(configuration: &Path) -> Result<AskSettings, AskSettingsReadError> {
    let document = read_configuration(configuration)?;
    Ok(AskSettings {
        launcher: configured_ask_launcher(&document, configuration)?,
        model: configured_ask_model(&document, configuration)?,
    })
}

/// Reads `ask.launcher` alone, so an invalid model does not hide it. It reads a file, so call it
/// where blocking is allowed.
pub fn read_ask_launcher(configuration: &Path) -> Result<AskLauncher, AskSettingsReadError> {
    configured_ask_launcher(&read_configuration(configuration)?, configuration)
}

/// Sets `ask.launcher` in `document`, adding the `ask` table when it is missing and keeping
/// everything else as written.
///
/// # Errors
///
/// Returns an error when `ask` is not a table.
pub fn set_ask_launcher(
    document: &mut DocumentMut,
    launcher: &AskLauncher,
    configuration: &Path,
) -> Result<(), AskSettingsReadError> {
    let ask = document
        .entry(ASK_TABLE)
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or_else(|| AskSettingsReadError::TableInvalid {
            configuration: configuration.to_owned(),
        })?;
    ask.insert(ASK_LAUNCHER_KEY, toml_edit::value(launcher.as_str()));
    Ok(())
}

fn configured_ask_launcher(
    document: &DocumentMut,
    configuration: &Path,
) -> Result<AskLauncher, AskSettingsReadError> {
    let Some(launcher) =
        ask_table(document, configuration)?.and_then(|ask| ask.get(ASK_LAUNCHER_KEY))
    else {
        return Ok(AskLauncher::default());
    };
    launcher
        .as_str()
        .and_then(|launcher| AskLauncher::try_new(launcher.to_owned()).ok())
        .ok_or_else(|| AskSettingsReadError::LauncherInvalid {
            configuration: configuration.to_owned(),
        })
}

fn configured_ask_model(
    document: &DocumentMut,
    configuration: &Path,
) -> Result<AskModel, AskSettingsReadError> {
    let Some(model) = ask_table(document, configuration)?.and_then(|ask| ask.get(ASK_MODEL_KEY))
    else {
        return Ok(AskModel::default());
    };
    model
        .as_str()
        .and_then(|model| AskModel::try_new(model.to_owned()).ok())
        .ok_or_else(|| AskSettingsReadError::ModelInvalid {
            configuration: configuration.to_owned(),
        })
}

fn ask_table<'document>(
    document: &'document DocumentMut,
    configuration: &Path,
) -> Result<Option<&'document dyn TableLike>, AskSettingsReadError> {
    let Some(ask) = document.get(ASK_TABLE) else {
        return Ok(None);
    };
    ask.as_table_like()
        .map(Some)
        .ok_or_else(|| AskSettingsReadError::TableInvalid {
            configuration: configuration.to_owned(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATH: &str = "config.toml";

    fn read(contents: &str) -> Result<AskSettings, AskSettingsReadError> {
        let document = contents.parse().unwrap();
        let path = Path::new(PATH);
        Ok(AskSettings {
            launcher: configured_ask_launcher(&document, path)?,
            model: configured_ask_model(&document, path)?,
        })
    }

    #[test]
    fn the_settings_default_until_the_configuration_names_valid_ones() {
        for absent in ["", "[server]\nport = 7000\n", "[ask]\n"] {
            assert_eq!(read(absent).unwrap(), AskSettings::default(), "{absent:?}");
        }
        let settings = read("[ask]\nmodel = 'opus'\nlauncher = 'claude-alt'\n").unwrap();
        assert_eq!(settings.model.as_str(), "opus");
        assert_eq!(settings.launcher.as_str(), "claude-alt");
        assert!(matches!(
            read("ask = 1\n"),
            Err(AskSettingsReadError::TableInvalid { .. })
        ));
        for invalid in [
            "[ask]\nmodel = 5\n",
            "[ask]\nmodel = ''\n",
            "[ask]\nmodel = 'two words'\n",
        ] {
            assert!(
                matches!(
                    read(invalid),
                    Err(AskSettingsReadError::ModelInvalid { .. })
                ),
                "{invalid}"
            );
        }
        for invalid in [
            "[ask]\nlauncher = 5\n",
            "[ask]\nlauncher = ''\n",
            "[ask]\nlauncher = 'HOME=/tmp'\n",
        ] {
            assert!(
                matches!(
                    read(invalid),
                    Err(AskSettingsReadError::LauncherInvalid { .. })
                ),
                "{invalid}"
            );
        }
    }

    #[test]
    fn setting_the_launcher_keeps_the_rest_of_the_document_as_written() {
        let launcher = AskLauncher::try_new("claude-alt".to_owned()).unwrap();
        let path = Path::new(PATH);
        let mut document: DocumentMut = "# Mine\n[ask]\nmodel = 'opus' # fast\n".parse().unwrap();
        set_ask_launcher(&mut document, &launcher, path).unwrap();
        assert_eq!(
            document.to_string(),
            "# Mine\n[ask]\nmodel = 'opus' # fast\nlauncher = \"claude-alt\"\n"
        );
        let mut document: DocumentMut = "[server]\nport = 7000\n".parse().unwrap();
        set_ask_launcher(&mut document, &launcher, path).unwrap();
        assert_eq!(
            document.to_string(),
            "[server]\nport = 7000\n\n[ask]\nlauncher = \"claude-alt\"\n"
        );
        let mut document: DocumentMut = "ask = 1\n".parse().unwrap();
        assert!(matches!(
            set_ask_launcher(&mut document, &launcher, path),
            Err(AskSettingsReadError::TableInvalid { .. })
        ));
    }
}
