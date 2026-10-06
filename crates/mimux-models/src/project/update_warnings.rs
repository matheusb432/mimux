use super::changes::ProjectChanges;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ProjectUpdateWarning {
    MuxSessionRenamed,
    DirectoryRenamed,
}

impl ProjectUpdateWarning {
    const PRESENTATION_ORDER: [Self; 2] = [Self::MuxSessionRenamed, Self::DirectoryRenamed];

    const fn is_triggered_by(self, changes: &ProjectChanges) -> bool {
        match self {
            Self::MuxSessionRenamed => !changes.mux_session_name.is_unchanged(),
            Self::DirectoryRenamed => !changes.directory.is_unchanged(),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProjectUpdateWarnings(Vec<ProjectUpdateWarning>);

impl ProjectUpdateWarnings {
    #[must_use]
    pub fn derive(changes: &ProjectChanges) -> Self {
        ProjectUpdateWarning::PRESENTATION_ORDER
            .into_iter()
            .filter(|warning| warning.is_triggered_by(changes))
            .collect()
    }

    #[must_use]
    pub fn unacknowledged(&self, acknowledged: &[ProjectUpdateWarning]) -> Self {
        self.0
            .iter()
            .copied()
            .filter(|warning| !acknowledged.contains(warning))
            .collect()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[must_use]
    pub fn as_slice(&self) -> &[ProjectUpdateWarning] {
        &self.0
    }
}

impl FromIterator<ProjectUpdateWarning> for ProjectUpdateWarnings {
    fn from_iter<I: IntoIterator<Item = ProjectUpdateWarning>>(warnings: I) -> Self {
        let received = warnings.into_iter().collect::<Vec<_>>();
        Self(
            ProjectUpdateWarning::PRESENTATION_ORDER
                .into_iter()
                .filter(|warning| received.contains(warning))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{ProjectChanges, ProjectUpdateWarning, ProjectUpdateWarnings};
    use crate::{
        PatchField, ProjectColor, ProjectFileIgnoreMode, ProjectMuxSessionName, ProjectName,
        ProjectPath, ProjectPushNotifications, SetField, ViewableFileExtensions,
        project::upload_directory::ProjectUploadDirectory,
    };

    fn rename() -> ProjectChanges {
        ProjectChanges {
            directory: SetField::Set(ProjectPath::try_new("/srv/mimux-next".into()).unwrap()),
            mux_session_name: SetField::Set(
                ProjectMuxSessionName::try_new("mimux-next".to_owned()).unwrap(),
            ),
            ..ProjectChanges::default()
        }
    }

    #[test]
    fn derives_no_warnings_for_fields_without_session_consequences() {
        let warnings = ProjectUpdateWarnings::derive(&ProjectChanges {
            display_name: SetField::Set(ProjectName::try_new("Mimux".to_owned()).unwrap()),
            color: PatchField::Set(ProjectColor::default()),
            viewable_extensions: SetField::Set(ViewableFileExtensions::default()),
            file_ignore_mode: SetField::Set(ProjectFileIgnoreMode::ShowAll),
            upload_directory: SetField::Set(ProjectUploadDirectory::default()),
            push_notifications: SetField::Set(ProjectPushNotifications::Disabled),
            ..ProjectChanges::default()
        });

        assert!(warnings.is_empty());
    }

    #[test]
    fn derives_session_and_directory_warnings_in_presentation_order() {
        let warnings = ProjectUpdateWarnings::derive(&rename());

        assert_eq!(
            warnings.as_slice(),
            [
                ProjectUpdateWarning::MuxSessionRenamed,
                ProjectUpdateWarning::DirectoryRenamed
            ]
        );
    }

    #[test]
    fn collecting_deduplicates_and_orders_warnings() {
        let warnings = [
            ProjectUpdateWarning::DirectoryRenamed,
            ProjectUpdateWarning::MuxSessionRenamed,
            ProjectUpdateWarning::DirectoryRenamed,
        ]
        .into_iter()
        .collect::<ProjectUpdateWarnings>();

        assert_eq!(
            warnings.as_slice(),
            [
                ProjectUpdateWarning::MuxSessionRenamed,
                ProjectUpdateWarning::DirectoryRenamed
            ]
        );
    }

    #[test]
    fn unacknowledged_keeps_only_warnings_missing_from_the_acknowledgements() {
        let warnings = ProjectUpdateWarnings::derive(&rename());

        let remaining = warnings.unacknowledged(&[ProjectUpdateWarning::MuxSessionRenamed]);

        assert_eq!(
            remaining.as_slice(),
            [ProjectUpdateWarning::DirectoryRenamed]
        );
        assert!(warnings.unacknowledged(warnings.as_slice()).is_empty());
    }
}
