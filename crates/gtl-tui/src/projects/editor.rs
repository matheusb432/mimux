use gtl_models::{paths::ProjectName, projects::comparison::ComparisonBranch};
use gtl_wire::viewer::{
    EditSettingsRequest, FieldUpdate, ViewerUserSettings,
    projects::{UpdateViewerProject, ViewerProject},
};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent},
    layout::{Margin, Rect},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph},
};

use crate::{
    browser::{self, Ellipsis},
    chrome,
    document::printable,
    keys,
    screen::{EditorTarget, Target},
    text_input::TextInput,
    theme::ThemeStyles,
};

const EDITOR_WIDTH_MAX: u16 = 64;
const EDITOR_ROWS: u16 = 11;
const SAVE_LABEL: &str = " Enter Save ";
const CANCEL_LABEL: &str = " Esc Cancel ";
const BRANCH_CORRECTION: &str = "Enter a local branch name, such as main or release/next.";
const DISCARD_PROMPT: &str = "Unsaved changes. Press Esc again to discard them.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditorField {
    Branch,
    Confirmation,
}

pub(in crate::projects) enum EditorOutcome {
    Editing,
    Closed,
    Save(Box<ProjectSave>),
}

/// The changes a saved project editor sends, in the order the server applies them.
pub(crate) struct ProjectSave {
    pub comparison: Option<UpdateViewerProject>,
    pub confirmation: Option<EditSettingsRequest>,
    pub name: ProjectName,
}

pub(in crate::projects) struct ProjectEditor {
    project: ViewerProject,
    branch: TextInput,
    no_confirmation: bool,
    /// The saved viewer push exemption, unknown while settings are unavailable.
    no_confirmation_saved: Option<bool>,
    focus: EditorField,
    message: String,
    pub saving: bool,
    discard_armed: bool,
    geometry: EditorGeometry,
}

#[derive(Default)]
struct EditorGeometry {
    frame: Rect,
    rows: [Rect; 9],
    save: Rect,
    cancel: Rect,
}

impl ProjectEditor {
    pub fn new(project: ViewerProject, settings: Option<&ViewerUserSettings>) -> Self {
        let no_confirmation_saved = settings.map(|settings| {
            settings
                .viewer_push_no_confirmation_projects
                .contains(&project.name)
        });
        Self {
            branch: TextInput::new(project.comparison_branch.as_ref()),
            project,
            no_confirmation: no_confirmation_saved.unwrap_or(false),
            no_confirmation_saved,
            focus: EditorField::Branch,
            message: String::new(),
            saving: false,
            discard_armed: false,
            geometry: EditorGeometry::default(),
        }
    }

    fn confirmation_changed(&self) -> bool {
        self.no_confirmation_saved
            .is_some_and(|saved| saved != self.no_confirmation)
    }

    fn dirty(&self) -> bool {
        self.branch.as_str() != self.project.comparison_branch.as_ref()
            || self.confirmation_changed()
    }

    pub fn failed(&mut self, message: String) {
        self.saving = false;
        self.message = message;
    }

    pub fn key(&mut self, key: KeyEvent, settings: Option<&ViewerUserSettings>) -> EditorOutcome {
        if self.saving {
            return EditorOutcome::Editing;
        }
        match key.code {
            KeyCode::Esc => return self.cancel(),
            KeyCode::Enter => return self.save(settings),
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Up | KeyCode::Down => {
                self.focus = match self.focus {
                    EditorField::Branch => EditorField::Confirmation,
                    EditorField::Confirmation => EditorField::Branch,
                };
            }
            KeyCode::Char(' ') if self.focus == EditorField::Confirmation => {
                self.toggle_confirmation();
            }
            KeyCode::Backspace if self.focus == EditorField::Branch => {
                self.branch.pop();
                self.edited();
            }
            _ if self.focus == EditorField::Branch => {
                if let Some(character) = keys::typed_character(key) {
                    self.branch.push(character);
                    self.edited();
                }
            }
            _ => {}
        }
        EditorOutcome::Editing
    }

    pub fn click(
        &mut self,
        target: EditorTarget,
        settings: Option<&ViewerUserSettings>,
    ) -> EditorOutcome {
        if self.saving {
            return EditorOutcome::Editing;
        }
        match target {
            EditorTarget::Branch => self.focus = EditorField::Branch,
            EditorTarget::Confirmation => {
                self.focus = EditorField::Confirmation;
                self.toggle_confirmation();
            }
            EditorTarget::Save => return self.save(settings),
            EditorTarget::Cancel => return self.cancel(),
        }
        EditorOutcome::Editing
    }

    fn toggle_confirmation(&mut self) {
        if self.no_confirmation_saved.is_some() {
            self.no_confirmation = !self.no_confirmation;
            self.edited();
        }
    }

    fn edited(&mut self) {
        self.discard_armed = false;
        self.message.clear();
    }

    fn cancel(&mut self) -> EditorOutcome {
        if self.dirty() && !self.discard_armed {
            self.discard_armed = true;
            DISCARD_PROMPT.clone_into(&mut self.message);
            return EditorOutcome::Editing;
        }
        EditorOutcome::Closed
    }

    fn save(&mut self, settings: Option<&ViewerUserSettings>) -> EditorOutcome {
        if !self.dirty() {
            return EditorOutcome::Closed;
        }
        let Ok(branch) = ComparisonBranch::try_new(self.branch.as_str().trim().to_owned()) else {
            BRANCH_CORRECTION.clone_into(&mut self.message);
            return EditorOutcome::Editing;
        };
        let comparison = (branch != self.project.comparison_branch).then(|| UpdateViewerProject {
            path: self.project.path.clone(),
            comparison_branch: FieldUpdate::Update(branch),
            expected_comparison_branch: self.project.comparison_branch.clone(),
        });
        let confirmation = settings
            .filter(|_| self.confirmation_changed())
            .map(|settings| self.confirmation_request(settings));
        self.saving = true;
        "Saving…".clone_into(&mut self.message);
        EditorOutcome::Save(Box::new(ProjectSave {
            comparison,
            confirmation,
            name: self.project.name.clone(),
        }))
    }

    fn confirmation_request(&self, settings: &ViewerUserSettings) -> EditSettingsRequest {
        let mut names = settings.viewer_push_no_confirmation_projects.clone();
        names.retain(|name| name != &self.project.name);
        if self.no_confirmation {
            names.push(self.project.name.clone());
            names.sort();
        }
        EditSettingsRequest {
            viewer_push_no_confirmation_projects: FieldUpdate::Update(names),
            expected_revision: Some(settings.revision),
            ..EditSettingsRequest::default()
        }
    }

    pub fn place(&mut self, area: Rect) {
        let width = area.width.min(EDITOR_WIDTH_MAX);
        let height = area.height.min(EDITOR_ROWS);
        let frame = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        let inner = frame.inner(Margin {
            horizontal: 2,
            vertical: 1,
        });
        let rows = std::array::from_fn(|index| {
            let y = inner
                .y
                .saturating_add(u16::try_from(index).unwrap_or(u16::MAX));
            Rect::new(inner.x, y, inner.width, 1).intersection(inner)
        });
        let actions = rows[8];
        let save_width = u16::try_from(SAVE_LABEL.len()).unwrap_or(u16::MAX);
        let save = Rect {
            width: save_width.min(actions.width),
            ..actions
        };
        let cancel = Rect::new(
            save.right().saturating_add(2),
            actions.y,
            u16::try_from(CANCEL_LABEL.len()).unwrap_or(u16::MAX),
            actions.height,
        )
        .intersection(actions);
        self.geometry = EditorGeometry {
            frame,
            rows,
            save,
            cancel,
        };
    }

    pub fn push_targets(&self, targets: &mut Vec<(Rect, Target)>) {
        let geometry = &self.geometry;
        targets.extend([
            (geometry.rows[1], Target::Editor(EditorTarget::Branch)),
            (geometry.rows[4], Target::Editor(EditorTarget::Confirmation)),
            (geometry.save, Target::Editor(EditorTarget::Save)),
            (geometry.cancel, Target::Editor(EditorTarget::Cancel)),
        ]);
    }

    pub fn draw(&self, frame: &mut Frame<'_>, theme: &ThemeStyles, hover: Option<Target>) {
        let geometry = &self.geometry;
        let width = |row: Rect| usize::from(row.width);
        let title = browser::fit(
            &format!("Edit {}", printable(self.project.name.as_ref())),
            usize::from(geometry.frame.width.saturating_sub(6)),
            Ellipsis::Trailing,
        );
        frame.render_widget(Clear, geometry.frame);
        frame.render_widget(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(theme.accent)
                .title(Line::styled(format!(" {title} "), theme.accent_bold))
                .style(theme.surface),
            geometry.frame,
        );
        let focused = |field| {
            if self.focus == field {
                theme.accent_bold
            } else {
                theme.text_bold
            }
        };
        let branch = format!(
            "{}{}",
            printable(self.branch.as_str()),
            if self.focus == EditorField::Branch {
                "▏"
            } else {
                ""
            }
        );
        let checkbox = if self.no_confirmation { "[x]" } else { "[ ]" };
        let confirmation_hint = if self.no_confirmation_saved.is_some() {
            "Skip the viewer's push confirmation for this project."
        } else {
            "Unavailable until the settings load."
        };
        let lines = [
            Line::styled("Comparison branch", focused(EditorField::Branch)),
            Line::styled(
                browser::fit(&branch, width(geometry.rows[1]), Ellipsis::Leading),
                theme.selected,
            ),
            Line::styled(
                browser::fit(
                    "Used when the current branch has no upstream.",
                    width(geometry.rows[2]),
                    Ellipsis::Trailing,
                ),
                theme.muted,
            ),
            Line::default(),
            Line::from(vec![
                Span::styled(format!("{checkbox} "), focused(EditorField::Confirmation)),
                Span::styled("No confirmation on push in the viewer", theme.text),
            ]),
            Line::styled(
                browser::fit(
                    confirmation_hint,
                    width(geometry.rows[5]),
                    Ellipsis::Trailing,
                ),
                theme.muted,
            ),
            Line::default(),
            Line::styled(
                browser::fit(&self.message, width(geometry.rows[7]), Ellipsis::Trailing),
                theme.accent,
            ),
        ];
        for (line, area) in lines.into_iter().zip(geometry.rows) {
            frame.render_widget(Paragraph::new(line), area);
        }
        for (label, area, target, style) in [
            (
                SAVE_LABEL,
                geometry.save,
                EditorTarget::Save,
                theme.selected_control,
            ),
            (
                CANCEL_LABEL,
                geometry.cancel,
                EditorTarget::Cancel,
                theme.text,
            ),
        ] {
            frame.render_widget(
                Paragraph::new(label).style(chrome::hovered(
                    style,
                    hover == Some(Target::Editor(target)),
                )),
                area,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use gtl_models::projects::catalogue::{ProjectId, ProjectStatus};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::*;

    fn project() -> ViewerProject {
        ViewerProject {
            favorite: false,
            id: ProjectId::try_new("EXMP".to_owned()).unwrap(),
            path: std::path::PathBuf::from("//fixture.invalid/repositories/example")
                .try_into()
                .unwrap(),
            name: "example".to_owned().try_into().unwrap(),
            comparison_branch: "main".to_owned().try_into().unwrap(),
            status: ProjectStatus::Active,
        }
    }

    fn press(editor: &mut ProjectEditor, code: KeyCode) -> EditorOutcome {
        editor.key(KeyEvent::new(code, KeyModifiers::NONE), None)
    }

    fn type_text(editor: &mut ProjectEditor, text: &str) {
        for character in text.chars() {
            press(editor, KeyCode::Char(character));
        }
    }

    #[test]
    fn saving_sends_only_a_changed_branch_and_rejects_invalid_names() -> Result<(), &'static str> {
        let mut editor = ProjectEditor::new(project(), None);
        assert!(matches!(
            press(&mut editor, KeyCode::Enter),
            EditorOutcome::Closed
        ));
        for _ in 0.."main".len() {
            press(&mut editor, KeyCode::Backspace);
        }
        type_text(&mut editor, "-bad");
        assert!(matches!(
            press(&mut editor, KeyCode::Enter),
            EditorOutcome::Editing
        ));
        assert_eq!(editor.message, BRANCH_CORRECTION);
        for _ in 0.."-bad".len() {
            press(&mut editor, KeyCode::Backspace);
        }
        type_text(&mut editor, "release/next");
        let EditorOutcome::Save(save) = press(&mut editor, KeyCode::Enter) else {
            return Err("expected a save");
        };
        assert!(save.confirmation.is_none());
        let comparison = save.comparison.ok_or("expected a comparison change")?;
        assert_eq!(
            comparison.comparison_branch,
            FieldUpdate::Update("release/next".to_owned().try_into().unwrap())
        );
        assert_eq!(comparison.expected_comparison_branch.as_ref(), "main");
        assert!(matches!(
            press(&mut editor, KeyCode::Esc),
            EditorOutcome::Editing
        ));
        Ok(())
    }

    #[test]
    fn leaving_with_unsaved_changes_asks_once_before_discarding() {
        let mut editor = ProjectEditor::new(project(), None);
        press(&mut editor, KeyCode::Tab);
        press(&mut editor, KeyCode::Char(' '));
        assert!(
            !editor.dirty(),
            "the exemption stays locked without settings"
        );
        press(&mut editor, KeyCode::Tab);
        type_text(&mut editor, "x");
        assert!(matches!(
            press(&mut editor, KeyCode::Esc),
            EditorOutcome::Editing
        ));
        assert_eq!(editor.message, DISCARD_PROMPT);
        assert!(matches!(
            press(&mut editor, KeyCode::Esc),
            EditorOutcome::Closed
        ));
    }
}
