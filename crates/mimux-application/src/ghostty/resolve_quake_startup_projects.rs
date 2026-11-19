//! Resolves the quake's startup projects against every project, so the quake opens the active
//! ones in configuration order and can say why it skips each other entry.

use mimux_models::{Project, ProjectId, ProjectReference, quake::QuakeStartupProjects};

use super::ports::DesktopClient;

/// One configured entry and what it named.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuakeStartupEntry {
    pub reference: ProjectReference,
    pub resolution: QuakeStartupResolution,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QuakeStartupResolution {
    /// An active project, whose session the quake opens.
    Active(Box<Project>),
    /// A paused project, which the quake skips until it is resumed.
    Paused(ProjectId),
    /// No project has the entry's ID or name.
    Unknown,
    /// More than one project goes by the entry's name, and none by its ID.
    Ambiguous(Vec<ProjectId>),
}

/// Resolves each entry in order: first as a project ID, then as a project name.
#[cqrsy::query]
pub async fn execute(
    startup_projects: QuakeStartupProjects,
    client: &impl DesktopClient,
) -> anyhow::Result<Vec<QuakeStartupEntry>> {
    let projects = client.projects().await?;
    Ok(startup_projects
        .as_slice()
        .iter()
        .map(|reference| QuakeStartupEntry {
            reference: reference.clone(),
            resolution: resolve(reference, &projects),
        })
        .collect())
}

fn resolve(reference: &ProjectReference, projects: &[Project]) -> QuakeStartupResolution {
    let by_id = reference
        .id()
        .and_then(|id| projects.iter().find(|project| project.id() == id));
    let mut named = projects
        .iter()
        .filter(|project| reference.names(project.display_name()));
    let project = match (by_id, named.next(), named.next()) {
        (Some(project), _, _) | (None, Some(project), None) => project,
        (None, None, _) => return QuakeStartupResolution::Unknown,
        (None, Some(first), Some(second)) => {
            return QuakeStartupResolution::Ambiguous(
                [first, second]
                    .into_iter()
                    .chain(named)
                    .map(|project| project.id().clone())
                    .collect(),
            );
        }
    };
    if project.is_active() {
        QuakeStartupResolution::Active(Box::new(project.clone()))
    } else {
        QuakeStartupResolution::Paused(project.id().clone())
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProjectStatus, quake::QuakeStartupProjects};

    use super::QuakeStartupResolution;
    use crate::ghostty::{
        resolve_quake_startup_projects,
        test_support::{Client, project},
    };

    fn paused(id: &str, name: &str) -> mimux_models::Project {
        let active = project(id, name);
        mimux_models::Project::new(
            active.id().clone(),
            active.display_name().clone(),
            active.mux_session_name().clone(),
            active.path().clone(),
            active.configured_color(),
            ProjectStatus::PAUSED,
        )
    }

    /// Each resolution in order, as `ID`, `paused ID`, `unknown`, or `ambiguous ID ID`.
    async fn resolve(client: &Client, entries: &[&str]) -> Vec<String> {
        let entries =
            QuakeStartupProjects::try_new(entries.iter().map(|&entry| entry.to_owned())).unwrap();
        resolve_quake_startup_projects::execute(entries, client)
            .await
            .unwrap()
            .into_iter()
            .map(|entry| match entry.resolution {
                QuakeStartupResolution::Active(project) => project.id().to_string(),
                QuakeStartupResolution::Paused(id) => format!("paused {id}"),
                QuakeStartupResolution::Unknown => "unknown".to_owned(),
                QuakeStartupResolution::Ambiguous(ids) => {
                    let ids: Vec<_> = ids.iter().map(ToString::to_string).collect();
                    format!("ambiguous {}", ids.join(" "))
                }
            })
            .collect()
    }

    #[tokio::test]
    async fn entries_name_projects_by_id_in_any_case_then_by_name_ignoring_case() {
        let mut client = Client::new();
        client.projects = vec![
            project("ORCA", "sea-notes"),
            paused("OWL", "deep-notes"),
            project("WORK", "planning"),
            project("PLAN", "work"),
            project("TWA", "twin"),
            project("TWB", "twin"),
        ];
        assert_eq!(
            resolve(
                &client,
                &[
                    "orca",
                    "DEEP-NOTES",
                    "sea-notes",
                    "work",
                    "Twin",
                    "owl",
                    "gone"
                ],
            )
            .await,
            [
                "ORCA",
                "paused OWL",
                "ORCA",
                "WORK",
                "ambiguous TWA TWB",
                "paused OWL",
                "unknown",
            ],
            "an ID wins over another project's name, and a spelled ID no project has falls back to \
             names"
        );
        assert_eq!(resolve(&client, &["plan", "twa"]).await, ["PLAN", "TWA"]);
    }
}
