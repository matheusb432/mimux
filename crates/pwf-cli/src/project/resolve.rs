use pwf_client::{
    pb::{GetProjectRequest, ListProjectsRequest, ProjectStatusFilter},
    project::ProjectClient,
};
use pwf_models::project::{ProjectId, ProjectSelector};

use crate::error::Error;

pub(crate) async fn resolve_project_id(
    selector: &ProjectSelector,
    client: &ProjectClient,
) -> Result<ProjectId, Error> {
    resolve_project_id_with_status(selector, client, ProjectStatusFilter::ActiveOnly).await
}

pub(crate) async fn resolve_project_id_with_status(
    selector: &ProjectSelector,
    client: &ProjectClient,
    status: ProjectStatusFilter,
) -> Result<ProjectId, Error> {
    resolve_project_with_status(selector, client, status)
        .await
        .map(|project| project.id)
}

/// The registered project, active or paused, whose directory contains the current directory.
///
/// Selection follows [`pwf_client::project::project_for_directory`], including worktrees beside a
/// checkout.
pub(crate) async fn resolve_project_id_for_working_directory(
    client: &ProjectClient,
) -> Result<Option<ProjectId>, Error> {
    let projects = client
        .list_projects(ListProjectsRequest {
            status: ProjectStatusFilter::IncludingPaused as i32,
        })
        .await?;
    let directory = std::env::current_dir().map_err(anyhow::Error::from)?;
    pwf_client::project::project_for_directory(&projects.projects, &directory)
        .map(|project| {
            ProjectId::try_new(project.id.as_str()).map_err(|error| {
                anyhow::anyhow!("pwf-server returned an invalid project ID: {error}").into()
            })
        })
        .transpose()
}

/// An eligible project's canonical ID and title.
pub(crate) struct ResolvedProject {
    pub(crate) id: ProjectId,
    pub(crate) title: String,
}

/// Reads an active project by ID or title, listing the choices when none matches.
pub(crate) async fn resolve_project(
    selector: &ProjectSelector,
    client: &ProjectClient,
) -> Result<ResolvedProject, Error> {
    resolve_project_with_status(selector, client, ProjectStatusFilter::ActiveOnly).await
}

async fn resolve_project_with_status(
    selector: &ProjectSelector,
    client: &ProjectClient,
    status: ProjectStatusFilter,
) -> Result<ResolvedProject, Error> {
    let status = status as i32;
    match client
        .get_project(GetProjectRequest {
            project: selector.to_string(),
            status,
        })
        .await
    {
        Ok(response) => {
            let id = ProjectId::try_new(response.id).map_err(|error| {
                anyhow::anyhow!("pwf-server returned an invalid project ID: {error}")
            })?;
            return Ok(ResolvedProject {
                id,
                title: response.title,
            });
        }
        Err(error) if error.is_not_found() => {}
        Err(error) => return Err(error.into()),
    }
    let projects = client.list_projects(ListProjectsRequest { status }).await?;
    let candidates = projects
        .projects
        .into_iter()
        .map(|project| ProjectCandidate {
            id: project.id,
            title: project.title,
        })
        .collect::<Vec<_>>();
    Err(Error::ProjectNotFound {
        input: selector_input(selector),
        suggestion: suggest_project(selector, &candidates),
        choices: candidates
            .iter()
            .map(|candidate| format!("{} ({})", candidate.id, candidate.title))
            .collect(),
    })
}

struct ProjectCandidate {
    id: String,
    title: String,
}

/// The selector as a user would type it: IDs in lowercase, titles as given.
fn selector_input(selector: &ProjectSelector) -> String {
    match selector {
        ProjectSelector::Id(id) => id.as_ref().to_ascii_lowercase(),
        ProjectSelector::Title(title) => title.to_string(),
    }
}

/// The one project whose ID or title is a single edit from the selector, ignoring ASCII case.
fn suggest_project(selector: &ProjectSelector, candidates: &[ProjectCandidate]) -> Option<String> {
    let input = selector.as_str().to_ascii_lowercase();
    let is_near = |text: &str| strsim::damerau_levenshtein(&input, &text.to_ascii_lowercase()) == 1;
    let mut matches = candidates.iter().filter_map(|candidate| {
        if is_near(&candidate.id) {
            Some(candidate.id.to_ascii_lowercase())
        } else if is_near(&candidate.title) {
            Some(candidate.title.clone())
        } else {
            None
        }
    });
    let suggestion = matches.next()?;
    matches.next().is_none().then_some(suggestion)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidates(projects: &[(&str, &str)]) -> Vec<ProjectCandidate> {
        projects
            .iter()
            .map(|(id, title)| ProjectCandidate {
                id: (*id).to_string(),
                title: (*title).to_string(),
            })
            .collect()
    }

    fn suggest(input: &str, projects: &[ProjectCandidate]) -> Option<String> {
        suggest_project(&input.parse().unwrap(), projects)
    }

    #[test]
    fn suggestions_cover_one_edit_and_suppress_ties() {
        let projects = candidates(&[("ABC", "alpha"), ("XYZ", "zeta")]);
        for input in ["AC", "ABCD", "ABD", "BAC", "ACB"] {
            assert_eq!(suggest(input, &projects).as_deref(), Some("abc"), "{input}");
        }
        for input in ["ABC", "ZZ", "CAB"] {
            assert_eq!(suggest(input, &projects), None, "{input}");
        }
        let ties = candidates(&[("ABC", "alpha"), ("ABD", "delta")]);
        assert_eq!(suggest("ABE", &ties), None);
        assert_eq!(suggest("ABE", &[]), None);
    }

    #[test]
    fn suggestions_cover_titles_one_edit_away() {
        let projects = candidates(&[("NOVA", "nova-go"), ("POD", "podcast")]);
        assert_eq!(suggest("nova-o", &projects).as_deref(), Some("nova-go"));
        assert_eq!(suggest("Podacst", &projects).as_deref(), Some("podcast"));
        assert_eq!(suggest("mimux", &projects), None);
    }
}
