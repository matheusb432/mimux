//! Terminal UI key bindings stored in `<platform config directory>/pwf/keys.toml`.
//!
//! The terminal UI owns action names and key syntax; this module owns the file's location and
//! shape.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::Deserialize;

pub const KEY_BINDINGS_FILE_NAME: &str = "keys.toml";

/// Keys per action name, in file order within each action; an empty list unbinds the action.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyBindings {
    pub keys_by_action: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, thiserror::Error)]
pub enum KeyBindingsError {
    #[error("cannot read key bindings {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid key bindings {}: {source}", path.display())]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum KeysFile {
    One(String),
    Many(Vec<String>),
}

impl KeyBindings {
    /// Returns `None` when the platform has no home directory.
    #[must_use]
    pub fn path() -> Option<PathBuf> {
        directories::BaseDirs::new().map(|directories| {
            directories
                .config_dir()
                .join("pwf")
                .join(KEY_BINDINGS_FILE_NAME)
        })
    }

    /// A missing file keeps every default.
    pub fn load_from(path: &Path) -> Result<Self, KeyBindingsError> {
        let source = match std::fs::read_to_string(path) {
            Ok(source) => source,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(source) => {
                return Err(KeyBindingsError::Read {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        let file: BTreeMap<String, KeysFile> =
            toml::from_str(&source).map_err(|source| KeyBindingsError::Parse {
                path: path.to_path_buf(),
                source,
            })?;
        Ok(Self {
            keys_by_action: file
                .into_iter()
                .map(|(action, keys)| {
                    let keys = match keys {
                        KeysFile::One(key) => vec![key],
                        KeysFile::Many(keys) => keys,
                    };
                    (action, keys)
                })
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{KeyBindings, KeyBindingsError};

    #[test]
    fn files_accept_one_key_or_a_list_per_action() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pwf/keys.toml");
        assert_eq!(
            KeyBindings::load_from(&path).unwrap(),
            KeyBindings::default()
        );
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "up = [\"Up\", \"f\"]\nquit = \"Q\"\nhelp = []\n").unwrap();
        let bindings = KeyBindings::load_from(&path).unwrap().keys_by_action;
        assert_eq!(bindings["up"], ["Up", "f"]);
        assert_eq!(bindings["quit"], ["Q"]);
        assert_eq!(bindings["help"], Vec::<String>::new());
        std::fs::write(&path, "up = 1").unwrap();
        assert!(matches!(
            KeyBindings::load_from(&path),
            Err(KeyBindingsError::Parse { .. })
        ));
    }
}
