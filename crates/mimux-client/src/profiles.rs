//! Profile reads and edits, with validated values in and out.

use mimux_models::{
    Profile, ProfileFileFilter, ProfileId, ProfileName, ProjectId,
    profiles::{
        appearance::ProfileAppearance,
        update::{ObservedChange, ProfileUpdate},
    },
    terminal_layout::TerminalLayoutId,
};
use mimux_wire::pb;

use crate::{MimuxClient, RpcError, decode_profile, request};

impl MimuxClient {
    pub async fn get_profile(&self, profile_id: ProfileId) -> Result<Profile, RpcError> {
        let profile = self
            .profiles()
            .get_profile(request(pb::GetProfileRequest {
                profile_id: *profile_id.as_ref(),
            }))
            .await?
            .into_inner()
            .profile
            .ok_or_else(RpcError::invalid_response)?;
        decode_profile(profile)
    }

    /// Creates an empty profile after the others, with an appearance no other profile uses.
    pub async fn create_profile(&self, name: &ProfileName) -> Result<ProfileId, RpcError> {
        let response = self
            .profiles()
            .create_profile(request(pb::CreateProfileRequest {
                profile_name: name.to_string(),
            }))
            .await?
            .into_inner();
        ProfileId::try_new(response.profile_id).map_err(|_| RpcError::invalid_response())
    }

    /// Renames a profile, replaces its projects, or both; repeating an applied update succeeds.
    pub async fn update_profile(&self, update: &ProfileUpdate) -> Result<(), RpcError> {
        self.profiles()
            .update_profile(request(update.into()))
            .await?;
        Ok(())
    }

    pub async fn delete_profile_project(
        &self,
        profile_id: ProfileId,
        project_id: &ProjectId,
    ) -> Result<(), RpcError> {
        self.profiles()
            .delete_profile_project(request(pb::DeleteProfileProjectRequest {
                profile_id: *profile_id.as_ref(),
                project_id: project_id.to_string(),
            }))
            .await?;
        Ok(())
    }

    /// Appends an active catalog project, leaving existing members in place.
    pub async fn add_profile_project(
        &self,
        profile_id: ProfileId,
        project_id: &ProjectId,
    ) -> Result<(), RpcError> {
        self.profiles()
            .add_profile_projects(request(pb::AddProfileProjectsRequest {
                profile_id: *profile_id.as_ref(),
                project_ids: vec![project_id.to_string()],
            }))
            .await?;
        Ok(())
    }

    /// The active profile, made the first one, or a new one named Default, when there is none.
    pub async fn ensure_active_profile(&self) -> Result<ProfileId, RpcError> {
        let response = self
            .profiles()
            .ensure_active_profile(request(pb::EnsureActiveProfileRequest {}))
            .await?
            .into_inner();
        ProfileId::try_new(response.profile_id).map_err(|_| RpcError::invalid_response())
    }

    pub async fn delete_profile(&self, profile_id: ProfileId) -> Result<(), RpcError> {
        self.profiles()
            .delete_profile(request(pb::DeleteProfileRequest {
                profile_id: *profile_id.as_ref(),
            }))
            .await?;
        Ok(())
    }

    /// Changes a profile's icon and color; repeating an applied change succeeds.
    pub async fn update_profile_appearance(
        &self,
        profile_id: ProfileId,
        appearance: ObservedChange<ProfileAppearance>,
    ) -> Result<(), RpcError> {
        self.profiles()
            .update_profile_appearance(request(pb::UpdateProfileAppearanceRequest {
                profile_id: *profile_id.as_ref(),
                appearance: Some(appearance.replacement.into()),
                appearance_observed: Some(appearance.observed.into()),
            }))
            .await?;
        Ok(())
    }

    pub async fn set_profile_file_filter(
        &self,
        profile_id: ProfileId,
        file_filter: ProfileFileFilter,
    ) -> Result<(), RpcError> {
        self.profiles()
            .set_profile_file_filter(request(pb::SetProfileFileFilterRequest {
                profile_id: *profile_id.as_ref(),
                file_filter: pb::ProfileFileFilter::from(file_filter).into(),
            }))
            .await?;
        Ok(())
    }

    /// Selects a profile's terminal layout, or the application default for none; repeating an
    /// applied change succeeds.
    pub async fn update_profile_terminal_layout(
        &self,
        profile_id: ProfileId,
        layout: ObservedChange<Option<TerminalLayoutId>>,
    ) -> Result<(), RpcError> {
        let encode = |layout: Option<TerminalLayoutId>| {
            Some(pb::ProfileTerminalLayout {
                terminal_layout_id: layout.map(|layout| *layout.as_ref()),
            })
        };
        self.profiles()
            .update_profile_terminal_layout(request(pb::UpdateProfileTerminalLayoutRequest {
                profile_id: *profile_id.as_ref(),
                terminal_layout: encode(layout.replacement),
                terminal_layout_observed: encode(layout.observed),
            }))
            .await?;
        Ok(())
    }
}
