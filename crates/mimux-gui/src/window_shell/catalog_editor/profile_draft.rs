//! A profile's details while a card edits them, parsed into the model's types when saved.

use mimux_models::{
    Profile, ProfileFileFilter, ProfileId, ProfileName, ProfileNameError,
    profiles::update::ObservedChange, terminal_layout::TerminalLayoutId,
};

use super::{
    bounded_text,
    project_draft::{follow, follow_text},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProfileEdit {
    Name(String),
    FileFilter(ProfileFileFilter),
    /// The application's default layout for none.
    TerminalLayout(Option<TerminalLayoutId>),
}

/// The details a save changes, each against what the card last read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileDetailChanges {
    pub profile_id: ProfileId,
    pub name: Option<ObservedChange<ProfileName>>,
    pub file_filter: Option<ProfileFileFilter>,
    pub terminal_layout: Option<ObservedChange<Option<TerminalLayoutId>>>,
}

impl ProfileDetailChanges {
    #[must_use]
    pub const fn is_unchanged(&self) -> bool {
        self.name.is_none() && self.file_filter.is_none() && self.terminal_layout.is_none()
    }
}

#[derive(Clone, Debug)]
pub(super) struct ProfileDraft {
    pub(super) name: String,
    pub(super) file_filter: ProfileFileFilter,
    pub(super) terminal_layout: Option<TerminalLayoutId>,
}

impl From<&Profile> for ProfileDraft {
    fn from(profile: &Profile) -> Self {
        Self {
            name: profile.name().to_string(),
            file_filter: profile.file_filter(),
            terminal_layout: profile.terminal_layout(),
        }
    }
}

impl ProfileDraft {
    pub(super) fn edit(&mut self, edit: ProfileEdit) {
        match edit {
            ProfileEdit::Name(name) => self.name = bounded_text(name),
            ProfileEdit::FileFilter(filter) => self.file_filter = filter,
            ProfileEdit::TerminalLayout(layout) => self.terminal_layout = layout,
        }
    }

    /// Follows the server's details with the fields left unedited.
    pub(super) fn follow(&mut self, saved: &Profile, profile: &Profile) {
        let current = Self::from(saved);
        let next = Self::from(profile);
        let name = self.name().ok();
        follow_text(
            &mut self.name,
            name.as_ref(),
            [saved.name(), profile.name()],
        );
        follow(
            &mut self.file_filter,
            &current.file_filter,
            next.file_filter,
        );
        follow(
            &mut self.terminal_layout,
            &current.terminal_layout,
            next.terminal_layout,
        );
    }

    fn name(&self) -> Result<ProfileName, ProfileNameError> {
        ProfileName::try_new(self.name.clone())
    }

    /// The names of the fields that differ from `saved`.
    pub(super) fn unsaved(&self, saved: &Profile) -> Vec<&'static str> {
        [
            ("name", self.name().ok().as_ref() != Some(saved.name())),
            ("folders", self.file_filter != saved.file_filter()),
            (
                "terminal layout",
                self.terminal_layout != saved.terminal_layout(),
            ),
        ]
        .into_iter()
        .filter_map(|(name, changed)| changed.then_some(name))
        .collect()
    }

    /// The details that differ from `saved`, or why the name is refused.
    pub(super) fn changes(
        &self,
        saved: &Profile,
        profiles: &[Profile],
    ) -> Result<ProfileDetailChanges, String> {
        let name = validated_name(&self.name, Some(saved.id()), profiles)?;
        Ok(ProfileDetailChanges {
            profile_id: saved.id(),
            name: (name != *saved.name()).then(|| ObservedChange {
                observed: saved.name().clone(),
                replacement: name,
            }),
            file_filter: (self.file_filter != saved.file_filter()).then_some(self.file_filter),
            terminal_layout: (self.terminal_layout != saved.terminal_layout()).then(|| {
                ObservedChange {
                    observed: saved.terminal_layout(),
                    replacement: self.terminal_layout,
                }
            }),
        })
    }
}

/// The name the profile `edited`, or a new one, takes, unless it is blank or another profile has
/// it.
pub(super) fn validated_name(
    name: &str,
    edited: Option<ProfileId>,
    profiles: &[Profile],
) -> Result<ProfileName, String> {
    let name = ProfileName::try_new(name.to_owned())
        .map_err(|_| "Enter a name for the profile.".to_owned())?;
    if profiles
        .iter()
        .any(|profile| Some(profile.id()) != edited && *profile.name() == name)
    {
        return Err(format!("Another profile is named {name}."));
    }
    Ok(name)
}
