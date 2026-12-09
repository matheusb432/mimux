//! Settings of the `[gui]` table in Mimux's configuration, which mimux-gui and its settings
//! picker read. A `[ghostty]` table supplies each setting the `[gui]` table leaves out.

use std::{
    fmt,
    path::{Path, PathBuf},
};

use thiserror::Error;
use toml_edit::{DocumentMut, Item};

/// Tables holding the settings, in the order they are searched.
const GUI_TABLES: [&str; 2] = ["gui", "ghostty"];

/// A dotted key in Mimux's configuration, such as `gui.settings.keys`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigurationKey(String);

impl ConfigurationKey {
    /// The key that `names`, such as `["gui", "settings", "keys"]`, reach from the top of the
    /// configuration.
    #[must_use]
    pub fn from_names(names: &[&str]) -> Self {
        Self(names.join("."))
    }

    /// The key of the setting `name` below this one.
    #[must_use]
    pub fn child(&self, name: &str) -> Self {
        Self(format!("{}.{name}", self.0))
    }
}

impl fmt::Display for ConfigurationKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A setting and the key the configuration sets it at.
#[derive(Debug)]
pub struct GuiSetting<'document> {
    /// Such as `gui.shader_catalog`, or `ghostty.shader_catalog` when `[ghostty]` supplies it.
    pub key: ConfigurationKey,
    pub item: &'document Item,
}

#[derive(Debug, Error)]
#[error("`{key}` in `{}` must be a table", configuration.display())]
pub struct GuiSettingTableError {
    pub key: ConfigurationKey,
    pub configuration: PathBuf,
}

/// Finds the setting at `path`, such as `["settings", "keys"]`, below `[gui]`, or below
/// `[ghostty]` when `[gui]` does not set it. `configuration` names the file in errors.
pub fn find_gui_setting<'document>(
    document: &'document DocumentMut,
    configuration: &Path,
    path: &[&str],
) -> Result<Option<GuiSetting<'document>>, GuiSettingTableError> {
    for table in GUI_TABLES {
        if let Some(setting) = find_below(document, configuration, table, path)? {
            return Ok(Some(setting));
        }
    }
    Ok(None)
}

fn find_below<'document>(
    document: &'document DocumentMut,
    configuration: &Path,
    table: &str,
    path: &[&str],
) -> Result<Option<GuiSetting<'document>>, GuiSettingTableError> {
    let Some(mut item) = document.get(table) else {
        return Ok(None);
    };
    let mut key = ConfigurationKey::from_names(&[table]);
    for name in path {
        if item.as_table_like().is_none() {
            return Err(GuiSettingTableError {
                key,
                configuration: configuration.to_owned(),
            });
        }
        let Some(child) = item.get(name) else {
            return Ok(None);
        };
        key = key.child(name);
        item = child;
    }
    Ok(Some(GuiSetting { key, item }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATH: [&str; 2] = ["settings", "keys"];

    fn found(text: &str) -> Option<(String, String)> {
        let document: DocumentMut = text.parse().unwrap();
        find_gui_setting(&document, Path::new("config.toml"), &PATH)
            .unwrap()
            .map(|setting| {
                (
                    setting.key.to_string(),
                    setting.item.to_string().trim().to_owned(),
                )
            })
    }

    fn table_error(text: &str) -> String {
        let document: DocumentMut = text.parse().unwrap();
        find_gui_setting(&document, Path::new("config.toml"), &PATH)
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn the_gui_table_supplies_a_setting_before_the_ghostty_table() {
        assert_eq!(
            found("[gui.settings]\nkeys = 1\n[ghostty.settings]\nkeys = 2\n"),
            Some(("gui.settings.keys".to_owned(), "1".to_owned()))
        );
        assert_eq!(
            found("[gui]\nshader_catalog = 'a'\n[ghostty.settings]\nkeys = 2\n"),
            Some(("ghostty.settings.keys".to_owned(), "2".to_owned()))
        );
        assert_eq!(found("[gui]\nshader_catalog = 'a'\n"), None);
        assert_eq!(found(""), None);
    }

    #[test]
    fn a_value_where_a_table_belongs_names_its_key() {
        assert_eq!(
            table_error("[gui]\nsettings = 3\n"),
            "`gui.settings` in `config.toml` must be a table"
        );
        assert_eq!(
            table_error("ghostty = 3\n"),
            "`ghostty` in `config.toml` must be a table"
        );
        assert_eq!(
            found("ghostty = 3\n[gui.settings]\nkeys = 1\n"),
            Some(("gui.settings.keys".to_owned(), "1".to_owned()))
        );
    }
}
