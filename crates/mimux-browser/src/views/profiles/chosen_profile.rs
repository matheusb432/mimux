//! The profile this app shows, which it keeps across boxes. Each box keeps its own active profile
//! and numbers profiles in its own database, so the app remembers its profile by the identity
//! every box gives it and the box it last saw it active on. On that box it follows the active
//! profile, as when the user switches it; on another box it makes the remembered profile active.

use std::{fmt, str::FromStr};

use leptos::{prelude::*, task::spawn_local};
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{MachineName, Profile, ProfileId, workspace::ProfileSharedId};
use mimux_wire::pb::SetActiveProfileRequest;

use super::api::query::{invalidate_profile_queries_with_client, use_get_active_profile};
use crate::{
    shared::{
        browser_storage::{BrowserStorageKey, local_storage},
        error::log_error,
        grpc::RequestError,
    },
    views::connections::{
        authentication_gate::ConnectionSession, connection_status::AuthenticationState,
        gateway::Gateway,
    },
};

const CHOSEN_PROFILE_STORAGE_KEY: BrowserStorageKey<ChosenProfile> =
    BrowserStorageKey::new("mimux.profile.v1");

/// The profile the app shows, and the box it last saw that profile active on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ChosenProfile {
    profile: ProfileSharedId,
    seen_on: MachineName,
}

impl FromStr for ChosenProfile {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (seen_on, profile) = value.split_once('\n').ok_or(())?;
        Ok(Self {
            profile: ProfileSharedId::try_new(profile.to_owned()).map_err(|_| ())?,
            seen_on: seen_on.parse().map_err(|_| ())?,
        })
    }
}

impl fmt::Display for ChosenProfile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}\n{}", self.seen_on, self.profile)
    }
}

/// What the app does about the profile `gateway` has active.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ProfileChoice {
    Keep,
    /// The app shows this profile from now on.
    Remember(ChosenProfile),
    /// The box numbers the remembered profile so; the app makes it active there.
    Select(ProfileId),
}

/// Decides what the app does about `active`, the profile the box `gateway` has active among
/// `profiles`: on the box the app last saw its profile on, it follows `active`; on another box it
/// selects the remembered profile when that box holds it.
pub(crate) fn choose_profile(
    chosen: Option<&ChosenProfile>,
    gateway: &MachineName,
    active: &Profile,
    profiles: &[Profile],
) -> ProfileChoice {
    let Some(active_shared) = active.shared_id() else {
        return ProfileChoice::Keep;
    };
    let remember = || {
        ProfileChoice::Remember(ChosenProfile {
            profile: active_shared.clone(),
            seen_on: gateway.clone(),
        })
    };
    let Some(chosen) = chosen else {
        return remember();
    };
    if chosen.profile == *active_shared {
        return if chosen.seen_on == *gateway {
            ProfileChoice::Keep
        } else {
            remember()
        };
    }
    if chosen.seen_on == *gateway {
        return remember();
    }
    profiles
        .iter()
        .find(|profile| profile.shared_id() == Some(&chosen.profile))
        .map_or_else(remember, |profile| ProfileChoice::Select(profile.id()))
}

fn read_chosen_profile() -> Option<ChosenProfile> {
    local_storage().and_then(|storage| CHOSEN_PROFILE_STORAGE_KEY.read(&storage).ok().flatten())
}

fn remember_chosen_profile(chosen: &ChosenProfile) {
    if let Some(storage) = local_storage() {
        let _ = CHOSEN_PROFILE_STORAGE_KEY.write(&storage, chosen);
    }
}

/// Keeps the app's profile across boxes: when the app is paired, and after each move to another
/// box, it reads that box's active profile and profiles fresh and selects the remembered one;
/// while it stays on one box, it follows the box's active profile.
pub(crate) fn follow_chosen_profile() {
    let session = expect_context::<ConnectionSession>();
    let gateway = expect_context::<Gateway>();
    let client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    Effect::new(move |previous: Option<Option<u64>>| {
        let paired = session.state.get() == AuthenticationState::Paired;
        let generation = paired.then(|| gateway.generation());
        if generation.is_some() && previous != Some(generation) {
            let client = client.clone();
            spawn_local(async move { choose_on_gateway_or_log(&client, query_client).await });
        }
        generation
    });
    let active = use_get_active_profile();
    Effect::new(move |_| {
        let Some(Ok(Some(active))) = active.get() else {
            return;
        };
        let (Some(gateway), Some(chosen)) =
            (gateway.machine().name().cloned(), read_chosen_profile())
        else {
            return;
        };
        // Answers from another box than the one the app last saw its profile on wait for the
        // fresh reading above.
        if chosen.seen_on == gateway
            && let ProfileChoice::Remember(chosen) =
                choose_profile(Some(&chosen), &gateway, &active, &[])
        {
            remember_chosen_profile(&chosen);
        }
    });
}

async fn choose_on_gateway_or_log(client: &MimuxClient, query_client: QueryClient) {
    if let Err(error) = choose_on_gateway(client, query_client).await {
        log_error(
            "keeping this app's profile on another computer failed",
            error,
        );
    }
}

/// Reads the active profile and profiles of the box `client` calls and applies the choice.
async fn choose_on_gateway(
    client: &MimuxClient,
    query_client: QueryClient,
) -> Result<(), RequestError> {
    let Some(gateway) = client.gateway_machine().name().cloned() else {
        return Ok(());
    };
    let Some(active) = client.active_profile().await? else {
        return Ok(());
    };
    let active = Profile::try_from(active).map_err(|_| RequestError::InvalidResponse)?;
    let profiles = client.list_profiles().await?;
    match choose_profile(read_chosen_profile().as_ref(), &gateway, &active, &profiles) {
        ProfileChoice::Keep => {}
        ProfileChoice::Remember(chosen) => remember_chosen_profile(&chosen),
        ProfileChoice::Select(profile_id) => {
            client
                .profiles()
                .set_active_profile(request(SetActiveProfileRequest {
                    profile_id: *profile_id.as_ref(),
                }))
                .await?;
            invalidate_profile_queries_with_client(query_client);
            if let Some(shared) = profiles
                .iter()
                .find(|profile| profile.id() == profile_id)
                .and_then(Profile::shared_id)
            {
                remember_chosen_profile(&ChosenProfile {
                    profile: shared.clone(),
                    seen_on: gateway,
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProfileFileFilter, ProfileName, ProjectId};

    use super::*;

    fn shared(digit: char) -> ProfileSharedId {
        ProfileSharedId::try_new(digit.to_string().repeat(32)).unwrap()
    }

    fn machine(name: &str) -> MachineName {
        MachineName::try_new(name.to_owned()).unwrap()
    }

    fn profile(id: i64, shared_digit: char) -> Profile {
        Profile::try_new(
            ProfileId::try_new(id).unwrap(),
            ProfileName::try_new(format!("profile {id}")).unwrap(),
            Vec::<ProjectId>::new(),
            ProfileFileFilter::ProfileProjects,
            mimux_models::profiles::appearance::ProfileAppearance::try_new(
                "folder-git-2",
                "#f47700",
            )
            .unwrap(),
        )
        .unwrap()
        .with_shared_id(Some(shared(shared_digit)))
    }

    fn chosen(digit: char, seen_on: &str) -> ChosenProfile {
        ChosenProfile {
            profile: shared(digit),
            seen_on: machine(seen_on),
        }
    }

    #[test]
    fn another_box_selects_the_remembered_profile_by_its_own_number() {
        let gus_profiles = [profile(4, 'a'), profile(9, 'b')];
        assert_eq!(
            choose_profile(
                Some(&chosen('b', "tower")),
                &machine("gus"),
                &gus_profiles[0],
                &gus_profiles
            ),
            ProfileChoice::Select(ProfileId::try_new(9).unwrap())
        );
        assert_eq!(
            choose_profile(
                Some(&chosen('b', "tower")),
                &machine("gus"),
                &gus_profiles[1],
                &gus_profiles
            ),
            ProfileChoice::Remember(chosen('b', "gus")),
            "a box with the profile active already only moves where the app saw it"
        );
    }

    #[test]
    fn the_box_the_profile_was_seen_on_leads_when_its_active_profile_changes() {
        let tower_profiles = [profile(1, 'a'), profile(2, 'b')];
        assert_eq!(
            choose_profile(
                Some(&chosen('b', "tower")),
                &machine("tower"),
                &tower_profiles[0],
                &tower_profiles
            ),
            ProfileChoice::Remember(chosen('a', "tower"))
        );
        assert_eq!(
            choose_profile(
                Some(&chosen('a', "tower")),
                &machine("tower"),
                &tower_profiles[0],
                &tower_profiles
            ),
            ProfileChoice::Keep
        );
    }

    #[test]
    fn a_profile_another_box_lacks_or_no_remembered_profile_follows_the_box() {
        let gus_profiles = [profile(4, 'a')];
        assert_eq!(
            choose_profile(
                Some(&chosen('c', "tower")),
                &machine("gus"),
                &gus_profiles[0],
                &gus_profiles
            ),
            ProfileChoice::Remember(chosen('a', "gus"))
        );
        assert_eq!(
            choose_profile(None, &machine("gus"), &gus_profiles[0], &gus_profiles),
            ProfileChoice::Remember(chosen('a', "gus"))
        );
        let unshared = gus_profiles[0].clone().with_shared_id(None);
        assert_eq!(
            choose_profile(Some(&chosen('a', "tower")), &machine("gus"), &unshared, &[]),
            ProfileChoice::Keep,
            "a box that predates shared ids keeps its own profile"
        );
    }

    #[test]
    fn the_remembered_profile_round_trips_through_storage() {
        let stored = chosen('a', "tower");
        assert_eq!(stored.to_string().parse::<ChosenProfile>(), Ok(stored));
        assert!("tower".parse::<ChosenProfile>().is_err());
    }
}
