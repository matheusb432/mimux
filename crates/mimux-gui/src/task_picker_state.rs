//! What the session window's task picker remembers between launches, kept as JSON in the port's
//! directory: the last dispatch's options and the model and prompt fields' recent values.

use std::path::Path;

use mimux_models::{
    connections::ConfiguredServerPort,
    task_session::{AgentModelName, AgentPrompt, TaskSessionSnippetId},
};
use mimux_wire::task_picker::{SavedTaskPicker, SavedTaskPickerChoices};

use crate::{
    port_state_file::PortStateFile,
    window_shell::task_picker::{TaskPickerChoices, TaskPickerRecents, TaskPickerState},
};

#[derive(Clone, Debug)]
pub struct TaskPickerStateFile {
    file: PortStateFile<SavedTaskPicker>,
}

impl TaskPickerStateFile {
    #[must_use]
    pub fn new(configuration: &Path, port: ConfiguredServerPort) -> Self {
        Self {
            file: PortStateFile::new(configuration, port, "task_picker.json"),
        }
    }

    /// Reads what the picker remembers. A missing file remembers nothing, fields it does not know
    /// are ignored, and a value that no longer parses, such as a model starting with `-`, is
    /// left out.
    pub fn load(&self) -> anyhow::Result<TaskPickerState> {
        Ok(state_from_saved(self.file.load_or_default()?))
    }

    /// Replaces the file whole, so a crash leaves the previous state or the new one, and leaves a
    /// file that already holds `state` untouched.
    pub fn save(&self, state: &TaskPickerState) -> anyhow::Result<()> {
        self.file.save(&saved_from_state(state))
    }
}

fn state_from_saved(saved: SavedTaskPicker) -> TaskPickerState {
    let choices = saved.last_dispatch;
    TaskPickerState {
        last_dispatch: TaskPickerChoices {
            snippets: choices
                .snippets
                .into_iter()
                .filter_map(|snippet| TaskSessionSnippetId::try_new(snippet).ok())
                .collect(),
            agent: choices.agent.and_then(|agent| agent.parse().ok()),
            effort: choices.effort.and_then(|effort| effort.parse().ok()),
            model: choices
                .model
                .and_then(|model| AgentModelName::try_new(model).ok()),
        },
        model_recents: TaskPickerRecents::new(
            saved
                .model_recents
                .into_iter()
                .filter_map(|model| AgentModelName::try_new(model).ok()),
        ),
        prompt_recents: TaskPickerRecents::new(
            saved
                .prompt_recents
                .into_iter()
                .filter_map(|prompt| AgentPrompt::try_new(prompt).ok()),
        ),
    }
}

fn saved_from_state(state: &TaskPickerState) -> SavedTaskPicker {
    let choices = &state.last_dispatch;
    SavedTaskPicker {
        last_dispatch: SavedTaskPickerChoices {
            snippets: choices
                .snippets
                .iter()
                .map(|snippet| snippet.as_str().to_owned())
                .collect(),
            agent: choices.agent.as_ref().map(ToString::to_string),
            effort: choices.effort.map(|effort| effort.as_str().to_owned()),
            model: choices
                .model
                .as_ref()
                .map(|model| model.as_str().to_owned()),
        },
        model_recents: state
            .model_recents
            .as_slice()
            .iter()
            .map(|model| model.as_str().to_owned())
            .collect(),
        prompt_recents: state
            .prompt_recents
            .as_slice()
            .iter()
            .map(|prompt| prompt.as_str().to_owned())
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use mimux_models::{
        agents::AgentHarness,
        task_session::{AgentAccountName, AgentChoice, TaskSessionEffort},
    };

    use super::*;

    fn file(directory: &Path) -> TaskPickerStateFile {
        TaskPickerStateFile::new(
            &directory.join("config.toml"),
            ConfiguredServerPort::try_new(7681).unwrap(),
        )
    }

    fn model(name: &str) -> AgentModelName {
        AgentModelName::try_new(name.to_owned()).unwrap()
    }

    fn prompt(text: &str) -> AgentPrompt {
        AgentPrompt::try_new(text.to_owned()).unwrap()
    }

    #[test]
    fn the_last_dispatch_and_recents_survive_a_relaunch_and_start_empty() {
        let directory = tempfile::tempdir().unwrap();
        let file = file(directory.path());
        assert_eq!(file.load().unwrap(), TaskPickerState::default());

        let state = TaskPickerState {
            last_dispatch: TaskPickerChoices {
                snippets: vec![
                    TaskSessionSnippetId::worktree(),
                    TaskSessionSnippetId::try_new("g".to_owned()).unwrap(),
                ],
                agent: Some(AgentChoice {
                    harness: AgentHarness::ClaudeCode,
                    account: Some(AgentAccountName::try_new("work".to_owned()).unwrap()),
                }),
                effort: Some(TaskSessionEffort::High),
                model: Some(model("opus")),
            },
            model_recents: TaskPickerRecents::new([model("opus"), model("sonnet")]),
            prompt_recents: TaskPickerRecents::new([prompt("Start with the tests")]),
        };
        file.save(&state).unwrap();
        assert_eq!(file.load().unwrap(), state);
        assert!(directory.path().join("gui/7681/task_picker.json").is_file());
    }

    #[test]
    fn unknown_fields_are_ignored_and_values_that_no_longer_parse_are_left_out() {
        let directory = tempfile::tempdir().unwrap();
        let file = file(directory.path());
        let path = directory.path().join("gui/7681/task_picker.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{
                "last_dispatch": {
                    "snippets": ["w", "a,b"],
                    "agent": "gemini",
                    "effort": "huge",
                    "model": "--dangerously-skip-permissions",
                    "pinned": true
                },
                "model_recents": ["opus", "-x", "opus", "sonnet"],
                "prompt_recents": ["two\nlines", "Review it"],
                "later": 1
            }"#,
        )
        .unwrap();
        assert_eq!(
            file.load().unwrap(),
            TaskPickerState {
                last_dispatch: TaskPickerChoices {
                    snippets: vec![TaskSessionSnippetId::worktree()],
                    ..TaskPickerChoices::default()
                },
                model_recents: TaskPickerRecents::new([model("opus"), model("sonnet")]),
                prompt_recents: TaskPickerRecents::new([prompt("Review it")]),
            }
        );

        fs::write(&path, r#"{"model_recents": "opus"}"#).unwrap();
        assert!(file.load().is_err(), "a malformed known field is refused");
    }
}
