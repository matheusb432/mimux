//! Where the `PushWard` key file is: `phone_card.key_file` in the user's `config.toml`, or else
//! [`PushWardKeyFile::NAME_DEFAULT`] beside that file.

use std::{
    io,
    path::{Path, PathBuf},
};

use thiserror::Error;

const PHONE_CARD_TABLE: &str = "phone_card";
const KEY_FILE_KEY: &str = "key_file";

#[derive(Debug, Error)]
pub enum PushWardKeyFileConfigError {
    #[error("reading `{}`", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("`{}` is not valid TOML: {detail}", path.display())]
    Syntax { path: PathBuf, detail: String },
    #[error("`phone_card` in `{}` {detail}", path.display())]
    Invalid { path: PathBuf, detail: String },
}

/// The file that holds the `PushWard` API key, which need not exist.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PushWardKeyFile(PathBuf);

impl PushWardKeyFile {
    /// The key file's name beside `config.toml` when `phone_card.key_file` names none.
    pub const NAME_DEFAULT: &str = "pushward-api-key";

    /// Reads `phone_card.key_file` from the `config.toml` at `config_path`. A path that starts
    /// with `~/` lies under `home` and a relative one beside `config.toml`; without the file,
    /// the table, or the key, the key file is [`Self::NAME_DEFAULT`] beside `config.toml`.
    pub fn from_config(
        config_path: &Path,
        home: &Path,
    ) -> Result<Self, PushWardKeyFileConfigError> {
        let text = match std::fs::read_to_string(config_path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(source) => {
                return Err(PushWardKeyFileConfigError::Read {
                    path: config_path.to_owned(),
                    source,
                });
            }
        };
        let document = text.parse::<toml_edit::DocumentMut>().map_err(|error| {
            PushWardKeyFileConfigError::Syntax {
                path: config_path.to_owned(),
                detail: error.to_string(),
            }
        })?;
        let configured =
            parse(&document).map_err(|detail| PushWardKeyFileConfigError::Invalid {
                path: config_path.to_owned(),
                detail,
            })?;
        let configured = configured.unwrap_or(Self::NAME_DEFAULT);
        let path = match configured.strip_prefix("~/") {
            Some(under_home) => home.join(under_home),
            None => config_path.parent().map_or_else(
                || PathBuf::from(configured),
                |directory| directory.join(configured),
            ),
        };
        Ok(Self(path))
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }

    #[must_use]
    pub fn into_path(self) -> PathBuf {
        self.0
    }
}

/// The configured key file as written, if any.
fn parse(document: &toml_edit::DocumentMut) -> Result<Option<&str>, String> {
    let Some(phone_card) = document.get(PHONE_CARD_TABLE) else {
        return Ok(None);
    };
    let phone_card = phone_card
        .as_table_like()
        .ok_or_else(|| "must be a table, as `[phone_card]` writes it".to_owned())?;
    if let Some((key, _)) = phone_card.iter().find(|(key, _)| *key != KEY_FILE_KEY) {
        return Err(format!("has the unknown key `{key}`"));
    }
    phone_card
        .get(KEY_FILE_KEY)
        .map(|path| {
            path.as_str().filter(|path| !path.is_empty()).ok_or_else(|| {
                format!(
                    "gives `{KEY_FILE_KEY}` a value that is not the key file's path as a string, \
                     such as \"~/keys/{}\"",
                    PushWardKeyFile::NAME_DEFAULT
                )
            })
        })
        .transpose()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    /// A `config.toml` in its own directory, and a home beside it.
    struct Fixture {
        directory: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                directory: tempfile::tempdir().unwrap(),
            }
        }

        fn config_directory(&self) -> PathBuf {
            self.directory.path().join("config")
        }

        fn config_path(&self) -> PathBuf {
            self.config_directory().join("config.toml")
        }

        fn home(&self) -> PathBuf {
            self.directory.path().join("home")
        }

        fn with_config(self, text: &str) -> Self {
            std::fs::create_dir_all(self.config_directory()).unwrap();
            std::fs::write(self.config_path(), text).unwrap();
            self
        }

        fn key_file(&self) -> Result<PathBuf, PushWardKeyFileConfigError> {
            PushWardKeyFile::from_config(&self.config_path(), &self.home())
                .map(|key_file| key_file.as_path().to_owned())
        }
    }

    #[test]
    fn without_the_setting_the_key_file_lies_beside_the_configuration() {
        let missing = Fixture::new();
        assert_eq!(
            missing.key_file().unwrap(),
            missing.config_directory().join("pushward-api-key")
        );
        for text in [
            "[remote]\nname = \"desktop\"\n",
            "[phone_card]\n",
            "phone_card = {}\n",
        ] {
            let fixture = Fixture::new().with_config(text);
            assert_eq!(
                fixture.key_file().unwrap(),
                fixture.config_directory().join("pushward-api-key"),
                "{text}"
            );
        }
    }

    #[test]
    fn the_setting_names_a_path_under_home_beside_the_configuration_or_absolute() {
        let under_home =
            Fixture::new().with_config("[phone_card]\nkey_file = \"~/keys/pushward\"\n");
        assert_eq!(
            under_home.key_file().unwrap(),
            under_home.home().join("keys/pushward")
        );

        let relative = Fixture::new().with_config("[phone_card]\nkey_file = \"keys/pushward\"\n");
        assert_eq!(
            relative.key_file().unwrap(),
            relative.config_directory().join("keys/pushward")
        );

        let elsewhere = tempfile::tempdir().unwrap();
        let absolute_path = elsewhere.path().join("pushward");
        let absolute = Fixture::new().with_config(&format!(
            "phone_card = {{ key_file = {:?} }}\n",
            absolute_path.to_str().unwrap()
        ));
        assert_eq!(absolute.key_file().unwrap(), absolute_path);
    }

    #[test]
    fn a_malformed_setting_is_refused_naming_the_table() {
        for text in [
            "phone_card = \"~/keys/pushward\"\n",
            "[phone_card]\nkey_file = 3\n",
            "[phone_card]\nkey_file = \"\"\n",
            "[phone_card]\nkey_file = [\"~/keys/pushward\"]\n",
            "[phone_card]\nkeyfile = \"~/keys/pushward\"\n",
        ] {
            let error = Fixture::new().with_config(text).key_file().unwrap_err();
            assert!(
                matches!(error, PushWardKeyFileConfigError::Invalid { .. }),
                "{text}: {error:?}"
            );
            assert!(
                error.to_string().starts_with("`phone_card` in"),
                "{text}: {error}"
            );
        }
    }

    #[test]
    fn an_unreadable_configuration_is_refused() {
        let syntax = Fixture::new().with_config("[phone_card\n");
        assert!(matches!(
            syntax.key_file(),
            Err(PushWardKeyFileConfigError::Syntax { .. })
        ));

        let directory = Fixture::new();
        std::fs::create_dir_all(directory.config_path()).unwrap();
        assert!(matches!(
            directory.key_file(),
            Err(PushWardKeyFileConfigError::Read { .. })
        ));
    }
}
