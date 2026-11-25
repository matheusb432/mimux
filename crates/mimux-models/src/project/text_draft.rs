use super::{Project, ProjectId, ProjectName, ProjectPath};

/// The text of a project's identifying fields while a form edits them, unparsed.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProjectTextDraft {
    pub project_id: String,
    pub display_name: String,
    pub directory: String,
    pub mux_session_name: String,
}

impl ProjectTextDraft {
    #[must_use]
    pub fn from_project(project: &Project) -> Self {
        Self {
            project_id: project.id().to_string(),
            display_name: project.display_name().to_string(),
            directory: project.path().to_string(),
            mux_session_name: project.mux_session_name().to_string(),
        }
    }

    /// A new project's fields as its folder's name suggests them, empty where it suggests none.
    #[must_use]
    pub fn suggested_from_directory(directory: &ProjectPath) -> Self {
        let name = directory
            .as_ref()
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let letters = name
            .chars()
            .filter(char::is_ascii_alphabetic)
            .map(|letter| letter.to_ascii_uppercase());
        let is_vowel = |letter: &char| matches!(letter, 'A' | 'E' | 'I' | 'O' | 'U' | 'Y');
        let candidate: String = letters
            .clone()
            .filter(|letter| !is_vowel(letter))
            .chain(letters.filter(is_vowel))
            .take(4)
            .collect();
        let project_id = ProjectId::try_new(candidate).map_or_default(|id| id.to_string());
        Self {
            mux_session_name: project_id.to_ascii_lowercase(),
            project_id,
            display_name: ProjectName::try_new(name.to_owned())
                .map_or_default(|name| name.to_string()),
            directory: directory.to_string(),
        }
    }

    fn suggested_from_directory_text(directory: String) -> Self {
        ProjectPath::try_new(directory.into())
            .map_or_default(|path| Self::suggested_from_directory(&path))
    }

    /// Takes `directory`, and with `suggest`, what its name suggests for each field the user left
    /// empty or as the previous folder suggested it.
    #[must_use]
    pub fn with_directory(&self, directory: String, suggest: bool) -> Self {
        let mut next = self.clone();
        next.directory.clone_from(&directory);
        if !suggest {
            return next;
        }
        let previous = Self::suggested_from_directory_text(self.directory.clone());
        let suggested = Self::suggested_from_directory_text(directory);
        for (current, old, suggestion) in [
            (
                &mut next.project_id,
                previous.project_id,
                suggested.project_id,
            ),
            (
                &mut next.display_name,
                previous.display_name,
                suggested.display_name,
            ),
            (
                &mut next.mux_session_name,
                previous.mux_session_name,
                suggested.mux_session_name,
            ),
        ] {
            if current.is_empty() || *current == old {
                *current = suggestion;
            }
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_suggestions_use_the_basename_and_a_deterministic_id() {
        let values = ProjectTextDraft::suggested_from_directory(
            &ProjectPath::try_new("/any/path/my-project".into()).unwrap(),
        );
        assert_eq!(values.display_name, "my-project");
        assert_eq!(values.project_id, "MPRJ");
        assert_eq!(values.mux_session_name, "mprj");
    }

    #[test]
    fn directory_edits_update_suggestions_without_overwriting_custom_fields() {
        let suggested = ProjectTextDraft::default().with_directory("/srv/mobile".to_owned(), true);
        let mut customized = suggested.clone();
        customized.display_name = "My workspace".to_owned();
        customized.mux_session_name = "custom-session".to_owned();
        let changed = customized.with_directory("/srv/terminal".to_owned(), true);
        assert_eq!(changed.project_id, "TRMN");
        assert_eq!(changed.display_name, "My workspace");
        assert_eq!(changed.mux_session_name, "custom-session");
        assert_eq!(changed.directory, "/srv/terminal");

        let updated = suggested.with_directory("/srv/terminal".to_owned(), false);
        assert_eq!(updated.project_id, suggested.project_id);
        assert_eq!(updated.display_name, suggested.display_name);
        assert_eq!(updated.mux_session_name, suggested.mux_session_name);
        let invalid = customized.with_directory("relative/path".to_owned(), true);
        assert_eq!(invalid.directory, "relative/path");
        assert_eq!(invalid.project_id, "");
        assert_eq!(invalid.display_name, "My workspace");
        assert_eq!(invalid.mux_session_name, "custom-session");

        let cleared = suggested.with_directory(String::new(), true);
        assert_eq!(cleared.project_id, "");
        assert_eq!(cleared.display_name, "");
        assert_eq!(cleared.mux_session_name, "");
        let replaced = cleared.with_directory("/srv/terminal".to_owned(), true);
        assert_eq!(replaced.project_id, "TRMN");
        assert_eq!(replaced.display_name, "terminal");
        assert_eq!(replaced.mux_session_name, "trmn");
    }

    #[test]
    fn directory_suggestions_fill_short_ids_with_remaining_letters() {
        for (directory, expected) in [
            ("/src/api/", "PAI"),
            ("/src/ae", "AE"),
            ("/src/rust2", "RSTU"),
        ] {
            let values = ProjectTextDraft::suggested_from_directory(
                &ProjectPath::try_new(directory.into()).unwrap(),
            );
            assert_eq!(values.project_id, expected);
            assert_eq!(values.mux_session_name, expected.to_ascii_lowercase());
        }
    }

    #[test]
    fn directory_suggestions_leave_unparseable_fields_empty() {
        for directory in ["/", "/src/x", "/src/123", "/src/日本語"] {
            let values = ProjectTextDraft::suggested_from_directory(
                &ProjectPath::try_new(directory.into()).unwrap(),
            );
            assert!(
                values.project_id.is_empty(),
                "unexpected ID for {directory}"
            );
            assert_eq!(values.mux_session_name, "");
        }
        let root =
            ProjectTextDraft::suggested_from_directory(&ProjectPath::try_new("/".into()).unwrap());
        assert_eq!(root.display_name, "");
    }
}
