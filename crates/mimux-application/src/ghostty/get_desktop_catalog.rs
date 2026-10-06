use mimux_models::{Profile, ProfileId};
use mimux_wire::ghostty::{Catalog, ProfileEntry, SessionEntry};

use super::ports::DesktopClient;

#[cqrsy::query]
pub async fn execute(
    profile_id: ProfileId,
    client: &impl DesktopClient,
) -> anyhow::Result<Catalog> {
    let profiles = client.profiles().await?;
    let profile = profiles.iter().find(|profile| profile.id() == profile_id);
    let projects = client.projects().await?;
    let live = client.sessions().await?;
    let mut sessions = Vec::new();
    for member in profile.into_iter().flat_map(Profile::projects) {
        if let Some(project) = projects.iter().find(|project| project.id() == member.id()) {
            for session in project.mux_session_name().allowed_session_names() {
                sessions.push(SessionEntry {
                    project: project.id().to_string(),
                    project_name: project.display_name().to_string(),
                    live: live.contains(&session),
                    session: session.to_string(),
                    color: project.appearance().color().to_string(),
                });
            }
        }
    }
    Ok(Catalog {
        profiles: profiles
            .into_iter()
            .map(|profile| ProfileEntry {
                id: *profile.id().as_ref(),
                name: profile.name().to_string(),
                color: profile.appearance().color().rgb().to_string(),
            })
            .collect(),
        sessions,
    })
}

#[cfg(test)]
mod tests {
    use crate::ghostty::{
        get_desktop_catalog,
        test_support::{Client, id},
    };

    #[tokio::test]
    async fn catalog_contains_only_selected_profile_sessions_and_their_live_status()
    -> anyhow::Result<()> {
        let client = Client::new();
        let catalog = get_desktop_catalog::execute(id(1), &client).await?;
        assert_eq!(catalog.profiles.len(), 2);
        assert_eq!(
            catalog
                .sessions
                .iter()
                .map(|entry| entry.session.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "alpha-1", "alpha-2"]
        );
        assert!(catalog.sessions.iter().all(|entry| entry.project == "ALP"));
        assert!(catalog.sessions[0].live);
        assert!(catalog.sessions[1..].iter().all(|entry| !entry.live));
        Ok(())
    }
}
