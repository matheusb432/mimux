use leptos::prelude::*;
use mimux_models::{
    CmdPaletteActionPlacement, CmdPaletteActionProfilePlacement, CmdPaletteMenuId,
    CmdPaletteMenuPlacementOption, ProfileId, ProfileName,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ActionPlacementProfileDraft {
    profile_name: ProfileName,
    menu_options: Vec<CmdPaletteMenuPlacementOption>,
    placement: CmdPaletteActionPlacement,
}

impl From<&CmdPaletteActionProfilePlacement> for ActionPlacementProfileDraft {
    fn from(profile: &CmdPaletteActionProfilePlacement) -> Self {
        Self {
            profile_name: profile.profile_name().clone(),
            menu_options: profile.menu_options().to_vec(),
            placement: profile.placement().clone(),
        }
    }
}

impl ActionPlacementProfileDraft {
    pub(super) const fn profile_id(&self) -> ProfileId {
        self.placement.profile_id()
    }

    pub(super) fn profile_name(&self) -> &ProfileName {
        &self.profile_name
    }

    pub(super) fn menu_options(&self) -> &[CmdPaletteMenuPlacementOption] {
        &self.menu_options
    }

    pub(super) fn selected_menu_ids(&self) -> &[CmdPaletteMenuId] {
        self.placement.command_palette_menu_ids()
    }

    pub(super) const fn keybar(&self) -> bool {
        self.placement.keybar()
    }

    fn placement(&self) -> CmdPaletteActionPlacement {
        self.placement.clone()
    }

    fn set_menu(&mut self, menu_id: CmdPaletteMenuId, selected: bool) {
        let Some(option_index) = self
            .menu_options
            .iter()
            .position(|option| option.menu_id() == menu_id)
        else {
            return;
        };
        let mut selected_menu_ids = self.selected_menu_ids().to_vec();
        let selected_index = selected_menu_ids
            .iter()
            .position(|selected_id| *selected_id == menu_id);
        match (selected, selected_index) {
            (true, None) => {
                selected_menu_ids.push(menu_id);
                selected_menu_ids.sort_by_key(|selected_id| {
                    self.menu_options
                        .iter()
                        .position(|option| option.menu_id() == *selected_id)
                        .unwrap_or(option_index)
                });
            }
            (false, Some(index)) => {
                selected_menu_ids.remove(index);
            }
            (true, Some(_)) | (false, None) => {}
        }
        if let Ok(placement) =
            CmdPaletteActionPlacement::try_new(self.profile_id(), selected_menu_ids, self.keybar())
        {
            self.placement = placement;
        }
    }

    fn set_keybar(&mut self, selected: bool) {
        if let Ok(placement) = CmdPaletteActionPlacement::try_new(
            self.profile_id(),
            self.selected_menu_ids().to_vec(),
            selected,
        ) {
            self.placement = placement;
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct ActionPlacementDraftState {
    draft: RwSignal<Option<Vec<ActionPlacementProfileDraft>>>,
    saved: RwSignal<Option<Vec<ActionPlacementProfileDraft>>>,
}

impl ActionPlacementDraftState {
    pub(super) fn new() -> Self {
        Self {
            draft: RwSignal::new(None),
            saved: RwSignal::new(None),
        }
    }

    pub(super) fn load(self, profiles: &[CmdPaletteActionProfilePlacement]) {
        let profiles = profiles
            .iter()
            .map(ActionPlacementProfileDraft::from)
            .collect::<Vec<_>>();
        self.draft.set(Some(profiles.clone()));
        self.saved.set(Some(profiles));
    }

    pub(super) fn dirty(self) -> bool {
        self.draft.get() != self.saved.get()
    }

    pub(super) fn profiles(self) -> Vec<ActionPlacementProfileDraft> {
        self.draft.get().unwrap_or_default()
    }

    pub(super) fn profile(self, profile_id: ProfileId) -> Option<ActionPlacementProfileDraft> {
        self.draft.with(|draft| {
            draft
                .as_ref()?
                .iter()
                .find(|profile| profile.profile_id() == profile_id)
                .cloned()
        })
    }

    pub(super) fn profile_name(self, profile_id: ProfileId) -> Option<ProfileName> {
        self.profile(profile_id)
            .map(|profile| profile.profile_name().clone())
    }

    pub(super) fn set_menu(self, profile_id: ProfileId, menu_id: CmdPaletteMenuId, selected: bool) {
        self.update_profile(profile_id, |profile| profile.set_menu(menu_id, selected));
    }

    pub(super) fn set_keybar(self, profile_id: ProfileId, selected: bool) {
        self.update_profile(profile_id, |profile| profile.set_keybar(selected));
    }

    pub(super) fn placements(self) -> Vec<CmdPaletteActionPlacement> {
        self.draft.with_untracked(|draft| {
            draft
                .as_ref()
                .map(|profiles| {
                    profiles
                        .iter()
                        .map(ActionPlacementProfileDraft::placement)
                        .collect()
                })
                .unwrap_or_default()
        })
    }

    pub(super) fn commit(self) {
        self.saved.set(self.draft.get_untracked());
    }

    fn update_profile(
        self,
        profile_id: ProfileId,
        update: impl FnOnce(&mut ActionPlacementProfileDraft),
    ) {
        self.draft.update(|draft| {
            let Some(profile) = draft.as_mut().and_then(|profiles| {
                profiles
                    .iter_mut()
                    .find(|profile| profile.profile_id() == profile_id)
            }) else {
                return;
            };
            update(profile);
        });
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{CmdPaletteItemLabel, CmdPaletteMenuPlacementOption};

    use super::*;

    fn profile(
        profile_id: i64,
        selected_menu_ids: Vec<i64>,
        keybar: bool,
    ) -> CmdPaletteActionProfilePlacement {
        let profile_id = ProfileId::try_new(profile_id).unwrap();
        let options = [1_i64, 2]
            .into_iter()
            .map(|menu_id| {
                CmdPaletteMenuPlacementOption::new(
                    CmdPaletteMenuId::try_new(profile_id.as_ref() * 10 + menu_id).unwrap(),
                    CmdPaletteItemLabel::try_new(if menu_id == 1 { "Main" } else { "Tools" })
                        .unwrap(),
                    menu_id == 1,
                )
            })
            .collect();
        let placement = CmdPaletteActionPlacement::try_new(
            profile_id,
            selected_menu_ids
                .into_iter()
                .map(|menu_id| {
                    CmdPaletteMenuId::try_new(profile_id.as_ref() * 10 + menu_id).unwrap()
                })
                .collect(),
            keybar,
        )
        .unwrap();
        CmdPaletteActionProfilePlacement::try_new(
            ProfileName::try_new(format!("profile-{profile_id}")).unwrap(),
            options,
            placement,
        )
        .unwrap()
    }

    #[test]
    fn draft_keeps_every_profile_and_existing_multi_menu_usage() {
        let state = ActionPlacementDraftState::new();
        state.load(&[profile(1, vec![1, 2], true), profile(2, Vec::new(), false)]);

        state.set_keybar(ProfileId::try_new(2).unwrap(), true);

        let placements = state.placements();
        assert_eq!(placements.len(), 2);
        assert_eq!(placements[0].command_palette_menu_ids().len(), 2);
        assert!(placements[0].keybar());
        assert!(placements[1].command_palette_menu_ids().is_empty());
        assert!(placements[1].keybar());
        assert!(state.dirty());
    }
}
