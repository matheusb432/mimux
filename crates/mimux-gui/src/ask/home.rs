//! The Ask home, the conversations' working directory: the persona Claude Code loads as its
//! `CLAUDE.md` and its project settings, which register `mimux ask context` as the
//! `UserPromptSubmit` hook and load the `CLAUDE.md` of a mounted project, whatever launcher starts
//! Claude Code. Mimux writes both before each conversation starts, from the built-in files and the
//! user's [overrides](AskHomeOverrides), which it only reads.

use std::{
    io,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use serde_json::{Map, Value};
use thiserror::Error;

use crate::{atomic_write::write_if_changed, configuration_directory};

/// The built-in Ask persona, written as `CLAUDE.md`.
pub const ASK_HOME_PERSONA: &str = include_str!("persona.md");
/// The built-in Claude Code settings of the conversations, written as `.claude/settings.json`.
pub const ASK_HOME_SETTINGS: &str = include_str!("settings.json");

/// The built-in settings as the JSON object a settings override is merged over.
#[expect(
    clippy::expect_used,
    reason = "the settings are built into the binary, and a unit test checks they are an object"
)]
static ASK_HOME_SETTINGS_OBJECT: LazyLock<Map<String, Value>> = LazyLock::new(|| {
    serde_json::from_str(ASK_HOME_SETTINGS).expect("the built-in Ask settings are a JSON object")
});

#[derive(Debug, Error)]
pub enum AskHomeWriteError {
    #[error("reading the Ask override `{}`", path.display())]
    OverrideUnreadable {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("the Ask settings override `{}` is not a JSON object of settings", path.display())]
    SettingsOverrideInvalid {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("writing `{}`", path.display())]
    Unwritable {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// The user's overrides of the Ask home, in `ask-overrides/` beside Mimux's configuration file:
/// its `CLAUDE.md` replaces the built-in persona, and its `settings.json` is merged over the
/// built-in settings as a JSON merge patch (RFC 7386). Either file applies only while it exists;
/// a symbolic link in its place or the folder's whose target is missing makes it unreadable
/// rather than absent.
/// The folder's name differs from the Ask home's, `ask/` beside the database, so the two stay
/// apart when the configuration and the database share a folder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AskHomeOverrides(PathBuf);

impl AskHomeOverrides {
    const DIRECTORY_NAME: &str = "ask-overrides";
    const PERSONA_FILE_NAME: &str = "CLAUDE.md";
    const SETTINGS_FILE_NAME: &str = "settings.json";

    /// The overrides beside the configuration file at `configuration`.
    #[must_use]
    pub fn from_configuration_path(configuration: &Path) -> Self {
        Self(configuration_directory::path(configuration).join(Self::DIRECTORY_NAME))
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }

    fn persona_path(&self) -> PathBuf {
        self.0.join(Self::PERSONA_FILE_NAME)
    }

    fn settings_path(&self) -> PathBuf {
        self.0.join(Self::SETTINGS_FILE_NAME)
    }

    /// The persona the home holds: the override's bytes, or the built-in persona.
    fn persona(&self) -> Result<Vec<u8>, AskHomeWriteError> {
        Ok(self
            .read(&self.persona_path())?
            .unwrap_or_else(|| ASK_HOME_PERSONA.as_bytes().to_vec()))
    }

    /// The settings the home holds: the built-in settings, with the override merged over them.
    fn settings(&self) -> Result<Vec<u8>, AskHomeWriteError> {
        let settings_path = self.settings_path();
        let Some(text) = self.read(&settings_path)? else {
            return Ok(ASK_HOME_SETTINGS.as_bytes().to_vec());
        };
        let patch = AskSettingsPatch::parse(&text).map_err(|source| {
            AskHomeWriteError::SettingsOverrideInvalid {
                path: settings_path,
                source,
            }
        })?;
        Ok(format!("{:#}\n", patch.applied_to(ASK_HOME_SETTINGS_OBJECT.clone())).into_bytes())
    }

    /// The contents of the override file at `path`, or none while it does not exist.
    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>, AskHomeWriteError> {
        let unreadable = |path: &Path, source| AskHomeWriteError::OverrideUnreadable {
            path: path.to_owned(),
            source,
        };
        match std::fs::read(path) {
            Ok(contents) => Ok(Some(contents)),
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                match [path, self.as_path()]
                    .into_iter()
                    .find(|link| is_broken_link(link))
                {
                    Some(link) => Err(unreadable(link, source)),
                    None => Ok(None),
                }
            }
            Err(source) => Err(unreadable(path, source)),
        }
    }
}

/// Whether `path` is a symbolic link whose target is missing.
fn is_broken_link(path: &Path) -> bool {
    path.is_symlink() && !path.exists()
}

/// A settings override: a JSON object whose members replace, merge into, or, when `null`,
/// remove the settings of the same name.
struct AskSettingsPatch(Map<String, Value>);

impl AskSettingsPatch {
    fn parse(text: &[u8]) -> Result<Self, serde_json::Error> {
        serde_json::from_slice(text).map(Self)
    }

    fn applied_to(self, settings: Map<String, Value>) -> Value {
        merge_patch(Value::Object(settings), Value::Object(self.0))
    }
}

/// Applies `patch` to `target` as RFC 7386 defines a JSON merge patch.
fn merge_patch(target: Value, patch: Value) -> Value {
    let Value::Object(patch) = patch else {
        return patch;
    };
    let mut target = match target {
        Value::Object(target) => target,
        _ => Map::new(),
    };
    for (name, value) in patch {
        let current = target.remove(&name);
        if !value.is_null() {
            target.insert(name, merge_patch(current.unwrap_or(Value::Null), value));
        }
    }
    Value::Object(target)
}

/// Writes the persona and the settings into `home`, each only when the file differs, after
/// reading both `overrides`, so an invalid override leaves the home as it was.
pub fn write(home: &Path, overrides: &AskHomeOverrides) -> Result<(), AskHomeWriteError> {
    let persona = overrides.persona()?;
    let settings = overrides.settings()?;
    for (path, contents) in [
        (home.join("CLAUDE.md"), persona),
        (home.join(".claude").join("settings.json"), settings),
    ] {
        write_if_changed(&path, &contents)
            .map_err(|source| AskHomeWriteError::Unwritable { path, source })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A configuration file's directory, whose `ask-overrides/` holds the overrides, and an Ask
    /// home beside it.
    struct Fixture {
        directory: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                directory: tempfile::tempdir().unwrap(),
            }
        }

        fn overrides(&self) -> AskHomeOverrides {
            AskHomeOverrides::from_configuration_path(
                &self.directory.path().join("config").join("config.toml"),
            )
        }

        fn write_override(&self, name: &str, contents: &str) -> PathBuf {
            let path = self.overrides().as_path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, contents).unwrap();
            path
        }

        fn home(&self) -> PathBuf {
            self.directory.path().join("home")
        }

        fn write_home(&self) -> Result<(), AskHomeWriteError> {
            write(&self.home(), &self.overrides())
        }

        fn persona(&self) -> String {
            std::fs::read_to_string(self.home().join("CLAUDE.md")).unwrap()
        }

        fn settings_text(&self) -> String {
            std::fs::read_to_string(self.home().join(".claude/settings.json")).unwrap()
        }

        fn settings(&self) -> Value {
            serde_json::from_str(&self.settings_text()).unwrap()
        }
    }

    /// Claude Code erases the prompt when a `UserPromptSubmit` hook exits 2, as a `mimux` that
    /// predates the subcommand does on its arguments, so the hook's status is discarded.
    #[test]
    fn the_settings_are_a_json_object_that_runs_the_context_hook_without_failing_the_prompt() {
        let settings = &*ASK_HOME_SETTINGS_OBJECT;
        assert_eq!(
            settings["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"],
            "mimux ask context || true"
        );
        assert_eq!(
            settings["env"]["CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD"],
            "1"
        );
    }

    #[test]
    fn a_persona_override_replaces_the_built_in_persona_and_stays_as_the_user_wrote_it() {
        let fixture = Fixture::new();
        let persona = "# Made-up persona\n\nAnswer in haiku.\n";
        let path = fixture.write_override("CLAUDE.md", persona);

        fixture.write_home().unwrap();

        assert_eq!(fixture.persona(), persona);
        assert_eq!(fixture.settings_text(), ASK_HOME_SETTINGS);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), persona);
        let override_names: Vec<_> = std::fs::read_dir(fixture.overrides().as_path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(override_names, ["CLAUDE.md"]);
    }

    #[test]
    fn a_settings_override_merges_over_the_built_in_settings() {
        let fixture = Fixture::new();
        let settings_override = r#"{
            "effortLevel": "high",
            "promptSuggestionEnabled": null,
            "env": { "MADE_UP_VARIABLE": "1" },
            "skillOverrides": { "made-up-skill": "on" }
        }"#;
        let path = fixture.write_override("settings.json", settings_override);

        fixture.write_home().unwrap();

        let mut expected: Value = serde_json::from_str(ASK_HOME_SETTINGS).unwrap();
        expected["effortLevel"] = json!("high");
        expected
            .as_object_mut()
            .unwrap()
            .remove("promptSuggestionEnabled");
        expected["env"]["MADE_UP_VARIABLE"] = json!("1");
        expected["skillOverrides"] = json!({ "made-up-skill": "on" });
        assert_eq!(fixture.settings(), expected);
        assert_eq!(fixture.persona(), ASK_HOME_PERSONA);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), settings_override);
    }

    #[test]
    fn a_removed_override_leaves_the_built_in_file_on_the_next_write() {
        let fixture = Fixture::new();
        let persona = fixture.write_override("CLAUDE.md", "# Made-up persona\n");
        let settings = fixture.write_override("settings.json", r#"{ "effortLevel": "low" }"#);
        fixture.write_home().unwrap();

        std::fs::remove_file(persona).unwrap();
        std::fs::remove_file(settings).unwrap();
        fixture.write_home().unwrap();

        assert_eq!(fixture.persona(), ASK_HOME_PERSONA);
        assert_eq!(fixture.settings_text(), ASK_HOME_SETTINGS);
    }

    #[test]
    fn a_settings_override_that_is_not_a_json_object_names_its_file_and_leaves_the_home() {
        for settings_override in ["", "{ \"effortLevel\": ", "[]", "\"high\""] {
            let fixture = Fixture::new();
            let path = fixture.write_override("settings.json", settings_override);
            fixture.write_override("CLAUDE.md", "# Made-up persona\n");

            let error = fixture.write_home().unwrap_err();

            assert!(
                matches!(&error, AskHomeWriteError::SettingsOverrideInvalid { path: named, .. } if *named == path),
                "{settings_override:?}: {error:?}"
            );
            assert!(error.to_string().contains(&path.display().to_string()));
            assert!(!fixture.home().exists(), "{settings_override:?}");
        }
    }

    /// Overrides installed as links into another checkout would otherwise fall back to the
    /// built-in files without a word once the checkout moves.
    #[test]
    fn an_override_link_whose_target_is_missing_is_named_and_leaves_the_home() {
        for name in [Some("CLAUDE.md"), Some("settings.json"), None] {
            let fixture = Fixture::new();
            let folder = fixture.overrides().as_path().to_owned();
            let link = name.map_or_else(|| folder.clone(), |name| folder.join(name));
            std::fs::create_dir_all(link.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(fixture.directory.path().join("moved"), &link).unwrap();

            let error = fixture.write_home().unwrap_err();

            assert!(
                matches!(&error, AskHomeWriteError::OverrideUnreadable { path, .. } if *path == link),
                "{name:?}: {error:?}"
            );
            assert!(error.to_string().contains(&link.display().to_string()));
            assert!(!fixture.home().exists(), "{name:?}");
        }
    }

    #[test]
    fn overrides_in_a_linked_folder_apply_and_a_missing_one_leaves_the_built_in_file() {
        let fixture = Fixture::new();
        let target = fixture.directory.path().join("checkout");
        std::fs::create_dir_all(&target).unwrap();
        let persona = "# Made-up persona\n";
        std::fs::write(target.join("CLAUDE.md"), persona).unwrap();
        let folder = fixture.overrides().as_path().to_owned();
        std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, &folder).unwrap();

        fixture.write_home().unwrap();

        assert_eq!(fixture.persona(), persona);
        assert_eq!(fixture.settings_text(), ASK_HOME_SETTINGS);
    }

    /// The Ask home is `ask/` beside the database, which can share the configuration's folder.
    #[test]
    fn a_home_in_the_configuration_folder_is_not_read_back_as_an_override() {
        let directory = tempfile::tempdir().unwrap();
        let overrides =
            AskHomeOverrides::from_configuration_path(&directory.path().join("config.toml"));
        let home = directory.path().join("ask");
        write(&home, &overrides).unwrap();
        // Stands in for the persona an earlier build wrote.
        std::fs::write(home.join("CLAUDE.md"), "# An earlier built-in persona\n").unwrap();

        write(&home, &overrides).unwrap();

        assert_eq!(
            std::fs::read_to_string(home.join("CLAUDE.md")).unwrap(),
            ASK_HOME_PERSONA
        );
        assert!(!overrides.as_path().exists());
    }

    #[test]
    fn merge_patches_follow_rfc_7386() {
        for (target, patch, merged) in [
            (
                json!({ "a": "b" }),
                json!({ "a": "c" }),
                json!({ "a": "c" }),
            ),
            (
                json!({ "a": "b" }),
                json!({ "b": "c" }),
                json!({ "a": "b", "b": "c" }),
            ),
            (
                json!({ "a": "b", "b": "c" }),
                json!({ "a": null }),
                json!({ "b": "c" }),
            ),
            (
                json!({ "a": ["b"] }),
                json!({ "a": "c" }),
                json!({ "a": "c" }),
            ),
            (
                json!({ "a": ["b"] }),
                json!({ "a": ["c"] }),
                json!({ "a": ["c"] }),
            ),
            (
                json!({ "a": "c" }),
                json!({ "a": ["b"] }),
                json!({ "a": ["b"] }),
            ),
            (
                json!({ "a": { "b": "c" } }),
                json!({ "a": { "b": "d", "c": null } }),
                json!({ "a": { "b": "d" } }),
            ),
            (
                json!({ "a": [{ "b": "c" }] }),
                json!({ "a": [1] }),
                json!({ "a": [1] }),
            ),
            (
                json!({ "e": null }),
                json!({ "a": 1 }),
                json!({ "e": null, "a": 1 }),
            ),
            (
                json!([1, 2]),
                json!({ "a": "b", "c": null }),
                json!({ "a": "b" }),
            ),
            (
                json!({}),
                json!({ "a": { "bb": { "ccc": null } } }),
                json!({ "a": { "bb": {} } }),
            ),
        ] {
            assert_eq!(
                merge_patch(target.clone(), patch.clone()),
                merged,
                "{target} + {patch}"
            );
        }
    }
}
