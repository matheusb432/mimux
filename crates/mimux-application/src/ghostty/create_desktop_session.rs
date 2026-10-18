use anyhow::Context as _;
use mimux_models::{SessionName, find_project_session_owner};

use super::ports::DesktopClient;

/// Creates a missing session in the active project that owns its name.
#[cqrsy::command]
pub async fn execute(session: SessionName, client: &impl DesktopClient) -> anyhow::Result<()> {
    let projects = client.projects().await?;
    let active_projects = projects
        .iter()
        .filter(|project| project.is_active())
        .collect::<Vec<_>>();
    let (project, _) = find_project_session_owner(&active_projects, &session, |project| {
        project.mux_session_name()
    })
    .with_context(|| format!("no active project owns session {session}"))?;
    client.create_session(project.id(), &session).await
}

#[cfg(test)]
mod tests {
    use crate::ghostty::{
        create_desktop_session,
        test_support::{Client, session},
    };

    #[tokio::test]
    async fn missing_indexed_session_is_created_in_its_owning_project() -> anyhow::Result<()> {
        let client = Client::new();
        create_desktop_session::execute(session("beta-14"), &client).await?;
        assert!(client.live.lock().unwrap().contains(&session("beta-14")));
        Ok(())
    }

    #[tokio::test]
    async fn session_without_an_owning_project_is_rejected() {
        let client = Client::new();
        assert!(
            create_desktop_session::execute(session("gamma"), &client)
                .await
                .is_err()
        );
        assert!(!client.live.lock().unwrap().contains(&session("gamma")));
    }
}
